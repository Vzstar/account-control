use super::*;

#[tokio::test]
async fn test_account_patch_distinguishes_null_from_an_omitted_proxy() {
    let h = TestHarness::new().await;
    let (_, proxy, account) = h
        .setup_account("代理变更人设", "checklist", "#E11D48", 18121, "Proxied Account")
        .await;
    let path = format!("/api/v1/accounts/{}", account.id);
    let renamed: ChannelAccount = h
        .json_req(
            Method::PATCH,
            &path,
            Some(json!({ "display_name": "Renamed Account" })),
            StatusCode::OK,
        )
        .await;
    assert_eq!(renamed.proxy_endpoint_id.as_deref(), Some(proxy.id.as_str()));
    assert_eq!(renamed.status, ChannelAccountStatus::Active);
    assert!(renamed.last_preflight_report.is_some());

    assert_eq!(
        h.request(
            Method::PATCH,
            &path,
            Some(json!({ "is_dev_direct": true })),
        )
        .await
        .0,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    let direct: ChannelAccount = h
        .json_req(
            Method::PATCH,
            &path,
            Some(json!({ "proxy_endpoint_id": null, "is_dev_direct": true })),
            StatusCode::OK,
        )
        .await;
    assert!(direct.is_dev_direct);
    assert!(direct.proxy_endpoint_id.is_none());
    assert_eq!(direct.status, ChannelAccountStatus::PendingAuth);
    assert!(direct.last_preflight_report.is_none());
    assert!(direct.last_canary_at.is_none());

    let logged_in: ChannelAccount = h
        .json_req(
            Method::POST,
            &format!("{path}/session/login"),
            None,
            StatusCode::OK,
        )
        .await;
    assert_eq!(logged_in.status, ChannelAccountStatus::Active);
    let login_request = h.browser.calls().pop().unwrap();
    assert_eq!(login_request.operation, BrowserOperation::OpenInteractiveSession);
    assert!(login_request.proxy.is_none());
    assert!(login_request.storage_state.is_none());
}

#[tokio::test]
async fn test_late_preflight_cannot_write_to_a_rebound_account_even_after_switching_back() {
    let h = TestHarness::new().await;
    let (_, _, account) = h
        .setup_account("预检换绑人设", "checklist", "#E11D48", 18122, "Rebound Account")
        .await;
    let path = format!("/api/v1/accounts/{}", account.id);
    let preflight = format!("{path}/preflight");
    let _: ChannelAccount = h
        .json_req(
            Method::PATCH,
            &path,
            Some(json!({ "execution_backend": "adspower", "external_profile_id": "profile-a" })),
            StatusCode::OK,
        )
        .await;
    for patch in [
        json!({ "external_profile_id": null }),
        json!({ "execution_backend": "bitbrowser" }),
    ] {
        assert_eq!(
            h.request(Method::PATCH, &path, Some(patch)).await.0,
            StatusCode::UNPROCESSABLE_ENTITY
        );
    }
    let (started, resume) = h
        .browser
        .pause_once(BrowserOperation::EnvironmentPreflight, &account.id);
    let change_binding = async {
        started.notified().await;
        for profile in ["profile-b", "profile-a"] {
            let updated: ChannelAccount = h
                .json_req(
                    Method::PATCH,
                    &path,
                    Some(json!({ "external_profile_id": profile })),
                    StatusCode::OK,
                )
                .await;
            assert_eq!(updated.external_profile_id.as_deref(), Some(profile));
            assert!(updated.last_preflight_report.is_none());
        }
        resume.notify_one();
    };
    let ((status, _), ()) =
        tokio::join!(h.request(Method::POST, &preflight, None), change_binding);
    assert_eq!(status, StatusCode::CONFLICT);
    let stored: Option<EnvironmentPreflightReport> = h
        .json_req(Method::GET, &preflight, None, StatusCode::OK)
        .await;
    assert!(stored.is_none());
    let events: Vec<AuditEvent> = h
        .json_req(Method::GET, "/api/v1/audit-events", None, StatusCode::OK)
        .await;
    assert_eq!(
        events
            .iter()
            .filter(|event| event.event_type == "environment_preflight_completed")
            .count(),
        1
    );

    let report: EnvironmentPreflightReport = h
        .json_req(Method::POST, &preflight, None, StatusCode::OK)
        .await;
    let stored: Option<EnvironmentPreflightReport> = h
        .json_req(Method::GET, &preflight, None, StatusCode::OK)
        .await;
    assert_eq!(stored, Some(report));
}

#[tokio::test]
async fn test_late_login_does_not_reactivate_a_rebound_account() {
    let h = TestHarness::new().await;
    let (_, _, account) = h
        .setup_account("登录换绑人设", "checklist", "#E11D48", 18123, "Login Race Account")
        .await;
    let path = format!("/api/v1/accounts/{}", account.id);
    let login = format!("{path}/session/login");
    let (started, resume) = h
        .browser
        .pause_once(BrowserOperation::OpenInteractiveSession, &account.id);
    let change_binding = async {
        started.notified().await;
        let _: ChannelAccount = h
            .json_req(
                Method::PATCH,
                &path,
                Some(json!({ "execution_backend": "adspower", "external_profile_id": "new" })),
                StatusCode::OK,
            )
            .await;
        resume.notify_one();
    };
    let ((status, _), ()) = tokio::join!(h.request(Method::POST, &login, None), change_binding);
    assert_eq!(status, StatusCode::CONFLICT);
    let accounts: Vec<ChannelAccount> = h
        .json_req(Method::GET, "/api/v1/accounts", None, StatusCode::OK)
        .await;
    assert_eq!(accounts[0].status, ChannelAccountStatus::PendingAuth);
    assert!(accounts[0].last_canary_at.is_none());
    let conn = Connection::open(&h.db_path).unwrap();
    let storage: Option<Vec<u8>> = conn
        .query_row(
            "SELECT storage_state_ciphertext FROM channel_accounts WHERE id = ?1",
            [&account.id],
            |row| row.get(0),
        )
        .unwrap();
    assert!(storage.is_none());
}

#[tokio::test]
async fn test_account_rebinding_waits_for_a_submitted_draft_to_be_resolved() {
    let h = TestHarness::new_with_config(|config| config.max_reconcile_attempts = 1).await;
    let (_, _, account) = h
        .setup_account("投递换绑人设", "checklist", "#E11D48", 18124, "Delivery Binding")
        .await;
    let path = format!("/api/v1/accounts/{}", account.id);
    let patch = json!({ "execution_backend": "adspower", "external_profile_id": "original" });
    let _: ChannelAccount = h
        .json_req(Method::PATCH, &path, Some(patch), StatusCode::OK)
        .await;
    let _: ChannelAccount = h
        .json_req(
            Method::POST,
            &format!("{path}/session/login"),
            None,
            StatusCode::OK,
        )
        .await;
    let delivery = h.queue_delivery(&account.id).await;
    h.browser.set_handler(|request| {
        let mut response = default_browser_response(request);
        match request.operation {
            BrowserOperation::UploadAndSaveDraft => {
                response.ok = false;
                response.remote_draft_id = None;
                response.error = Some(BrowserRunnerError {
                    code: RunnerErrorCode::SubmitAmbiguous,
                    message: "draft response was lost".to_string(),
                    screenshot_path: None,
                });
            }
            BrowserOperation::ReconcileDraft => {
                response.reconcile_status = Some(ReconcileStatus::Indeterminate);
            }
            _ => {}
        }
        response
    });
    h.clock.advance(Duration::seconds(90));
    let (started, resume) = h
        .browser
        .pause_once(BrowserOperation::UploadAndSaveDraft, &account.id);
    let replacement = json!({ "external_profile_id": "replacement" });
    let manager_change = json!({
        "settings_mode": "simple",
        "adspower_api_url": "http://127.0.0.1:50326"
    });
    let during_submission = async {
        tokio::time::timeout(std::time::Duration::from_secs(5), started.notified())
            .await
            .expect("the original binding reached the browser");
        assert_eq!(h.delivery(&delivery.id).await.status, DraftDeliveryStatus::Submitting);
        let status = h
            .request(Method::PATCH, &path, Some(replacement.clone()))
            .await
            .0;
        let settings_status = h
            .request(Method::PUT, "/api/v1/settings", Some(manager_change.clone()))
            .await
            .0;
        resume.notify_one();
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(settings_status, StatusCode::CONFLICT);
    };
    let (tick, ()) = tokio::join!(h.tick_scheduler(), during_submission);
    assert_eq!(tick.deliveries_processed, 1);
    assert_eq!(h.delivery(&delivery.id).await.status, DraftDeliveryStatus::Ambiguous);
    let renamed: ChannelAccount = h
        .json_req(
            Method::PATCH,
            &path,
            Some(json!({ "display_name": "Still Original" })),
            StatusCode::OK,
        )
        .await;
    assert_eq!(renamed.external_profile_id.as_deref(), Some("original"));
    assert_eq!(renamed.status, ChannelAccountStatus::Active);
    assert_eq!(
        h.request(Method::PATCH, &path, Some(replacement.clone())).await.0,
        StatusCode::CONFLICT
    );
    assert_eq!(
        h.request(Method::PUT, "/api/v1/settings", Some(manager_change.clone()))
            .await
            .0,
        StatusCode::CONFLICT
    );
    let settings: AppSettingsView = h
        .json_req(Method::GET, "/api/v1/settings", None, StatusCode::OK)
        .await;
    assert_eq!(settings.adspower_api_url, "http://127.0.0.1:50325");

    assert_eq!(h.tick_scheduler().await.reconciled_count, 1);
    assert_eq!(
        h.delivery(&delivery.id).await.status,
        DraftDeliveryStatus::NeedsManualReconciliation
    );
    let probe = h.browser.calls().pop().unwrap();
    assert_eq!(probe.operation, BrowserOperation::ReconcileDraft);
    assert_eq!(probe.external_profile_id.as_deref(), Some("original"));
    assert_eq!(
        h.request(Method::PATCH, &path, Some(replacement.clone())).await.0,
        StatusCode::CONFLICT
    );

    let resolved: DraftDelivery = h
        .json_req(
            Method::POST,
            &format!("/api/v1/deliveries/{}/reconcile", delivery.id),
            Some(json!({ "resolution": "mark_delivered", "remote_draft_id": "verified-draft" })),
            StatusCode::OK,
        )
        .await;
    assert_eq!(resolved.status, DraftDeliveryStatus::Delivered);
    let rebound: ChannelAccount = h
        .json_req(Method::PATCH, &path, Some(replacement), StatusCode::OK)
        .await;
    assert_eq!(rebound.external_profile_id.as_deref(), Some("replacement"));
    assert_eq!(rebound.status, ChannelAccountStatus::PendingAuth);
    assert!(rebound.last_preflight_report.is_none());
    let settings: AppSettingsView = h
        .json_req(Method::PUT, "/api/v1/settings", Some(manager_change), StatusCode::OK)
        .await;
    assert_eq!(settings.adspower_api_url, "http://127.0.0.1:50326");
}

#[tokio::test]
async fn test_browser_manager_address_change_invalidates_only_its_accounts() {
    let h = TestHarness::new().await;
    let (persona, _, builtin) = h
        .setup_account("配置换绑人设", "checklist", "#E11D48", 18128, "Builtin")
        .await;
    let create_and_login = |backend: &'static str| {
        let h = &h;
        let persona_id = &persona.id;
        async move {
            let external: ChannelAccount = h
                .json_req(
                    Method::POST,
                    "/api/v1/accounts",
                    Some(json!({
                        "persona_id": persona_id,
                        "platform": "xiaohongshu",
                        "display_name": backend,
                        "execution_backend": backend,
                        "external_profile_id": "common-profile"
                    })),
                    StatusCode::CREATED,
                )
                .await;
            h.json_req::<ChannelAccount>(
                Method::POST,
                &format!("/api/v1/accounts/{}/session/login", external.id),
                None,
                StatusCode::OK,
            )
            .await
        }
    };
    let ads = create_and_login("adspower").await;
    let bit = create_and_login("bitbrowser").await;
    let settings_path = "/api/v1/settings";
    let _: AppSettingsView = h
        .json_req(
            Method::PUT,
            settings_path,
            Some(json!({
                "settings_mode": "simple",
                "adspower_api_url": "HTTP://127.0.0.1:50325///"
            })),
            StatusCode::OK,
        )
        .await;
    let ads_preflight = format!("/api/v1/accounts/{}/preflight", ads.id);
    let retained: Option<EnvironmentPreflightReport> = h
        .json_req(Method::GET, &ads_preflight, None, StatusCode::OK)
        .await;
    assert_eq!(retained, ads.last_preflight_report);

    let (started, resume) = h
        .browser
        .pause_once(BrowserOperation::EnvironmentPreflight, &ads.id);
    let change_manager = async {
        tokio::time::timeout(std::time::Duration::from_secs(5), started.notified())
            .await
            .expect("the old browser manager preflight started");
        let _: AppSettingsView = h
            .json_req(
                Method::PUT,
                settings_path,
                Some(json!({
                    "settings_mode": "simple",
                    "adspower_api_url": "http://127.0.0.1:50326"
                })),
                StatusCode::OK,
            )
            .await;
        resume.notify_one();
    };
    let ((status, _), ()) = tokio::join!(h.request(Method::POST, &ads_preflight, None), change_manager);
    assert_eq!(status, StatusCode::CONFLICT);
    let accounts: Vec<ChannelAccount> = h
        .json_req(Method::GET, "/api/v1/accounts", None, StatusCode::OK)
        .await;
    let rebound = accounts.iter().find(|account| account.id == ads.id).unwrap();
    assert_eq!(rebound.status, ChannelAccountStatus::PendingAuth);
    assert_eq!(rebound.external_profile_id.as_deref(), Some("common-profile"));
    assert!(rebound.last_preflight_report.is_none());
    assert!(rebound.last_canary_at.is_none());
    for unaffected in [builtin, bit] {
        let current = accounts.iter().find(|account| account.id == unaffected.id).unwrap();
        assert_eq!(current.status, ChannelAccountStatus::Active);
        assert_eq!(current.last_preflight_report, unaffected.last_preflight_report);
    }

    let activated: ChannelAccount = h
        .json_req(
            Method::POST,
            &format!("/api/v1/accounts/{}/session/login", ads.id),
            None,
            StatusCode::OK,
        )
        .await;
    assert_eq!(activated.status, ChannelAccountStatus::Active);
    let login = h.browser.calls().pop().unwrap();
    assert_eq!(login.operation, BrowserOperation::OpenInteractiveSession);
    assert_eq!(login.backend_api_url.as_deref(), Some("http://127.0.0.1:50326"));
}

#[tokio::test]
async fn test_migration_invalidates_legacy_preflight_clearance_and_preserves_known_failures() {
    let h = TestHarness::new().await;
    let (_, _, passed) = h
        .setup_account("旧预检通过", "checklist", "#E11D48", 18125, "Legacy Pass")
        .await;
    let (_, _, failed) = h
        .setup_account("旧预检失败", "checklist", "#E11D48", 18126, "Legacy Fail")
        .await;
    h.browser.set_handler(|request| {
        let mut response = default_browser_response(request);
        if let Some(probe) = response.preflight_probe.as_mut() {
            probe.proxy_reachable = false;
            probe.proxy_error = Some("the proxy could not be reached".to_string());
        }
        response
    });
    let failed_path = format!("/api/v1/accounts/{}/preflight", failed.id);
    let failure: EnvironmentPreflightReport = h
        .json_req(Method::POST, &failed_path, None, StatusCode::OK)
        .await;
    assert_eq!(failure.status, EnvironmentPreflightStatus::Fail);
    let db = Connection::open(&h.db_path).unwrap();
    db.execute_batch("ALTER TABLE channel_accounts DROP COLUMN binding_revision")
        .unwrap();
    db.execute(
        "UPDATE channel_accounts
         SET last_preflight_report_json = json_remove(last_preflight_report_json, '$.observed_egress_ip'),
             last_egress_ip = NULL
         WHERE id = ?1",
        [&passed.id],
    )
    .unwrap();

    let vault = SecretVault::from_raw_bytes([0x42_u8; 32]);
    let reopened = Store::open(&h.db_path, vault.clone()).unwrap();
    let migrated = reopened.get_account(&passed.id).unwrap();
    assert_eq!(migrated.status, ChannelAccountStatus::Active);
    assert!(migrated.last_preflight_at.is_none());
    assert!(migrated.last_preflight_status.is_none());
    assert!(migrated.last_preflight_report.is_none());
    assert_eq!(
        reopened.get_account(&failed.id).unwrap().last_preflight_status,
        Some(EnvironmentPreflightStatus::Fail)
    );
    let observations = reopened.list_sibling_preflight_snapshots("none").unwrap();
    assert!(
        observations.iter().all(|account| account.last_egress_ip.is_none()
            && account.last_fingerprint_hash.is_none())
    );

    h.browser.set_handler(default_browser_response);
    let passed_path = format!("/api/v1/accounts/{}/preflight", passed.id);
    let new_report: EnvironmentPreflightReport = h
        .json_req(Method::POST, &passed_path, None, StatusCode::OK)
        .await;
    let reopened_again = Store::open(&h.db_path, vault).unwrap();
    assert_eq!(
        reopened_again.get_account(&passed.id).unwrap().last_preflight_report,
        Some(new_report)
    );
}

#[tokio::test]
async fn test_optional_preflight_preserves_known_failures_as_blockers() {
    let h = TestHarness::new_with_config(|config| config.enforce_preflight_before_exec = false).await;
    let (_, _, account) = h
        .setup_account("可选预检人设", "checklist", "#E11D48", 18127, "Optional Check")
        .await;
    assert!(account.last_preflight_status.is_none());
    h.browser.set_handler(|request| {
        let mut response = default_browser_response(request);
        if let Some(probe) = response.preflight_probe.as_mut() {
            probe.proxy_reachable = false;
        }
        response
    });
    let preflight = format!("/api/v1/accounts/{}/preflight", account.id);
    let failure: EnvironmentPreflightReport = h
        .json_req(Method::POST, &preflight, None, StatusCode::OK)
        .await;
    assert_eq!(failure.status, EnvironmentPreflightStatus::Fail);
    let login = format!("/api/v1/accounts/{}/session/login", account.id);
    assert_eq!(
        h.request(Method::POST, &login, None).await.0,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    h.browser.set_handler(default_browser_response);
    let _: EnvironmentPreflightReport = h
        .json_req(Method::POST, &preflight, None, StatusCode::OK)
        .await;
    let _: ChannelAccount = h
        .json_req(Method::POST, &login, None, StatusCode::OK)
        .await;
}
