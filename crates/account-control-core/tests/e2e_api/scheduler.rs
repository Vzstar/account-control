use super::*;

#[tokio::test]
async fn scheduler_rechecks_preflight_inside_the_submit_transition() {
    let h = TestHarness::new().await;
    let (_, _, account) = h
        .setup_account(
            "提交准入测试人设",
            "checklist",
            "#E11D48",
            18137,
            "Submission Admission",
        )
        .await;
    let delivery = h.queue_delivery(&account.id).await;
    h.clock.advance(Duration::minutes(2));

    let raw = Connection::open(&h.db_path).unwrap();
    raw.execute_batch(
        "CREATE TRIGGER fail_preflight_at_uploading
         AFTER UPDATE OF status ON draft_deliveries
         WHEN NEW.status = 'uploading'
         BEGIN
             UPDATE channel_accounts SET last_preflight_status = 'fail' WHERE id = NEW.account_id;
         END;",
    )
    .unwrap();

    h.tick_scheduler().await;
    let deferred = h.delivery(&delivery.id).await;
    assert_eq!(deferred.status, DraftDeliveryStatus::Scheduled);
    assert_eq!(deferred.attempt_count, 0);
    assert!(!h
        .browser
        .calls()
        .iter()
        .any(|call| call.operation == BrowserOperation::UploadAndSaveDraft));

    raw.execute_batch("DROP TRIGGER fail_preflight_at_uploading")
        .unwrap();
    let report: EnvironmentPreflightReport = h
        .json_req(
            Method::POST,
            &format!("/api/v1/accounts/{}/preflight", account.id),
            None,
            StatusCode::OK,
        )
        .await;
    assert_ne!(report.status, EnvironmentPreflightStatus::Fail);
    h.clock.advance(Duration::minutes(1));
    h.tick_scheduler().await;
    let delivered = h.delivery(&delivery.id).await;
    assert_eq!(delivered.status, DraftDeliveryStatus::Delivered);
    assert_eq!(delivered.attempt_count, 1);
}

#[tokio::test]
async fn scheduler_leases_after_canary_and_stops_when_preflight_consumes_the_lease() {
    let h = Arc::new(TestHarness::new().await);
    let (_, _, account) = h
        .setup_account(
            "租约测试人设",
            "checklist",
            "#E11D48",
            18130,
            "Lease Account",
        )
        .await;
    let delivery = h.queue_delivery(&account.id).await;
    h.clock.advance(Duration::hours(25));

    let (canary_started, resume_canary) = h
        .browser
        .pause_once(BrowserOperation::VerifySession, &account.id);
    let tick = tokio::spawn({
        let h = h.clone();
        async move { h.tick_scheduler().await }
    });
    let test_timeout = std::time::Duration::from_secs(5);
    tokio::time::timeout(test_timeout, canary_started.notified())
        .await
        .expect("daily canary started");
    let lease_acquired_at = h.clock.advance(Duration::seconds(240));
    let (preflight_started, resume_preflight) = h
        .browser
        .pause_once(BrowserOperation::EnvironmentPreflight, &account.id);
    resume_canary.notify_one();
    tokio::time::timeout(test_timeout, preflight_started.notified())
        .await
        .expect("delivery preflight started");

    let raw = Connection::open(&h.db_path).unwrap();
    let lease_expires_at: String = raw
        .query_row(
            "SELECT lease_expires_at FROM draft_deliveries WHERE id = ?1",
            [&delivery.id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(
        lease_expires_at,
        (lease_acquired_at + Duration::seconds(180)).to_rfc3339()
    );

    h.clock.advance(Duration::seconds(178));
    resume_preflight.notify_one();
    tokio::time::timeout(test_timeout, tick)
        .await
        .expect("delivery released after preflight")
        .unwrap();
    let deferred = h.delivery(&delivery.id).await;
    assert_eq!(deferred.status, DraftDeliveryStatus::Scheduled);
    assert_eq!(deferred.attempt_count, 0);
    assert!(!h
        .browser
        .calls()
        .iter()
        .any(|call| call.operation == BrowserOperation::UploadAndSaveDraft));

    h.clock.advance(Duration::minutes(1));
    h.tick_scheduler().await;
    assert_eq!(
        h.delivery(&delivery.id).await.status,
        DraftDeliveryStatus::Delivered
    );
}

#[tokio::test]
async fn scheduler_upload_times_out_using_the_lease_remaining_after_preflight() {
    let h = Arc::new(TestHarness::new().await);
    let (_, _, account) = h
        .setup_account(
            "提交超时人设",
            "checklist",
            "#E11D48",
            18134,
            "Upload Timeout",
        )
        .await;
    let delivery = h.queue_delivery(&account.id).await;
    h.clock.advance(Duration::hours(25));
    let target_id = account.id.clone();
    let clock = h.clock.clone();
    h.browser.set_handler(move |req| {
        if req.account_id == target_id && req.operation == BrowserOperation::EnvironmentPreflight {
            clock.advance(Duration::seconds(174));
        }
        default_browser_response(req)
    });
    let (upload_started, _resume_upload) = h
        .browser
        .pause_once(BrowserOperation::UploadAndSaveDraft, &account.id);
    let tick = tokio::spawn({
        let h = h.clone();
        async move { h.tick_scheduler().await }
    });

    let test_timeout = std::time::Duration::from_secs(5);
    tokio::time::timeout(test_timeout, upload_started.notified())
        .await
        .expect("upload started with time remaining");
    tokio::time::timeout(test_timeout, tick)
        .await
        .expect("upload stopped at the deadline based on the remaining lease")
        .unwrap();

    let timed_out = h.delivery(&delivery.id).await;
    assert_eq!(timed_out.status, DraftDeliveryStatus::Ambiguous);
    assert_eq!(timed_out.attempt_count, 1);
}

#[tokio::test]
async fn scheduler_cancellation_keeps_recovery_waiting_for_in_flight_upload() {
    let h = Arc::new(TestHarness::new_with_config(|config| config.lease_duration_secs = 7).await);
    let (_, _, account) = h
        .setup_account(
            "取消测试人设",
            "checklist",
            "#E11D48",
            18131,
            "Cancelled Tick",
        )
        .await;
    let delivery = h.queue_delivery(&account.id).await;
    h.clock.advance(Duration::minutes(2));
    let (upload_started, _resume_upload) = h
        .browser
        .pause_once(BrowserOperation::UploadAndSaveDraft, &account.id);
    let tick = tokio::spawn({
        let h = h.clone();
        async move { h.tick_scheduler().await }
    });
    let test_timeout = std::time::Duration::from_secs(5);
    tokio::time::timeout(test_timeout, upload_started.notified())
        .await
        .expect("upload started");
    tick.abort();
    assert!(tick.await.unwrap_err().is_cancelled());
    h.clock.advance(Duration::seconds(8));

    h.browser.set_handler(|req| {
        let mut resp = default_browser_response(req);
        if req.operation == BrowserOperation::ReconcileDraft {
            resp.reconcile_status = Some(ReconcileStatus::Found);
            resp.remote_draft_id = Some("reconciled-test-draft".to_string());
        }
        resp
    });
    let replacement_tick = h.tick_scheduler();
    tokio::pin!(replacement_tick);
    tokio::select! {
        biased;
        _ = &mut replacement_tick => panic!("recovery ran while the cancelled tick's runner was active"),
        () = std::future::ready(()) => {}
    }
    assert_eq!(
        h.delivery(&delivery.id).await.status,
        DraftDeliveryStatus::Submitting
    );
    let report = tokio::time::timeout(test_timeout, replacement_tick)
        .await
        .expect("runner timeout released the scheduler");
    assert_eq!(report.reconciled_count, 1);
    assert_eq!(
        h.delivery(&delivery.id).await.remote_draft_id.as_deref(),
        Some("reconciled-test-draft")
    );
    let calls = h.browser.calls();
    assert_eq!(
        calls
            .iter()
            .filter(|call| call.operation == BrowserOperation::UploadAndSaveDraft)
            .count(),
        1
    );
}

#[tokio::test]
async fn scheduler_shutdown_releases_a_delivery_still_in_preflight() {
    let h = Arc::new(TestHarness::new().await);
    let (_, _, account) = h
        .setup_account(
            "关停测试人设",
            "checklist",
            "#E11D48",
            18136,
            "Shutdown Account",
        )
        .await;
    let delivery = h.queue_delivery(&account.id).await;
    h.clock.advance(Duration::hours(25));
    let (preflight_started, resume_preflight) = h
        .browser
        .pause_once(BrowserOperation::EnvironmentPreflight, &account.id);
    let tick = tokio::spawn({
        let h = h.clone();
        async move { h.tick_scheduler().await }
    });
    let test_timeout = std::time::Duration::from_secs(5);
    tokio::time::timeout(test_timeout, preflight_started.notified())
        .await
        .expect("delivery preflight started");

    let shutdown = tokio::spawn({
        let h = h.clone();
        async move {
            h.orchestrator
                .shutdown
                .begin_shutdown(&h.orchestrator.store, test_timeout, h.clock.now())
                .await
                .unwrap()
        }
    });
    tokio::time::timeout(test_timeout, async {
        while !h.orchestrator.shutdown.is_shutting_down() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("shutdown stopped admission");
    resume_preflight.notify_one();

    tokio::time::timeout(test_timeout, tick)
        .await
        .expect("scheduler released its lease")
        .unwrap();
    assert!(
        tokio::time::timeout(test_timeout, shutdown)
            .await
            .expect("shutdown drained")
            .unwrap()
            .drained_cleanly
    );
    let released = h.delivery(&delivery.id).await;
    assert_eq!(released.status, DraftDeliveryStatus::Scheduled);
    assert_eq!(released.attempt_count, 0);
    assert!(!h
        .browser
        .calls()
        .iter()
        .any(|call| call.operation == BrowserOperation::UploadAndSaveDraft));
}

#[tokio::test]
async fn scheduler_releases_a_lease_that_cannot_get_a_browser_slot() {
    let h = TestHarness::new_with_config(|config| {
        config.max_concurrent_browsers = 1;
        config.lease_duration_secs = 1;
    })
    .await;
    let (_, _, account) = h
        .setup_account(
            "浏览器排队人设",
            "checklist",
            "#E11D48",
            18135,
            "Browser Slot",
        )
        .await;
    let delivery = h.queue_delivery(&account.id).await;
    h.clock.advance(Duration::minutes(2));
    let (canary_started, resume_canary) = h
        .browser
        .pause_once(BrowserOperation::VerifySession, &account.id);
    let canary_url = format!("/api/v1/accounts/{}/canary", account.id);
    let canary = h.request(Method::POST, &canary_url, None);
    tokio::pin!(canary);

    let test_timeout = std::time::Duration::from_secs(5);
    tokio::select! {
        response = &mut canary => panic!("canary finished before resuming: {}", response.0),
        started = tokio::time::timeout(test_timeout, canary_started.notified()) => {
            started.expect("manual canary took the only browser slot");
        }
    }
    tokio::time::timeout(test_timeout, h.tick_scheduler())
        .await
        .expect("delivery released its expired lease while the browser was occupied");
    let deferred = h.delivery(&delivery.id).await;
    assert_eq!(deferred.status, DraftDeliveryStatus::Scheduled);
    assert_eq!(deferred.attempt_count, 0);
    assert!(deferred.scheduled_at > h.clock.now());

    resume_canary.notify_one();
    assert_eq!(canary.await.0, StatusCode::OK);
    h.clock.advance(Duration::minutes(1));
    h.tick_scheduler().await;
    assert_eq!(
        h.delivery(&delivery.id).await.status,
        DraftDeliveryStatus::Delivered
    );
    assert_eq!(
        h.browser
            .calls()
            .iter()
            .filter(|call| call.operation == BrowserOperation::UploadAndSaveDraft)
            .count(),
        1
    );
}

#[tokio::test]
async fn scheduler_preflight_failures_leave_capacity_for_other_accounts() {
    let h = TestHarness::new_with_config(|config| config.max_concurrent_browsers = 1).await;
    let (_, _, blocked) = h
        .setup_account("预检测试人设", "checklist", "#E11D48", 18132, "Account A")
        .await;
    let (_, _, healthy) = h
        .setup_account("极简实操", "breakdown", "#0284C7", 18133, "Account B")
        .await;
    let blocked_delivery = h.queue_delivery(&blocked.id).await;
    h.clock.advance(Duration::minutes(2));
    let healthy_delivery = h.queue_delivery(&healthy.id).await;
    h.clock.advance(Duration::hours(25));

    let blocked_id = blocked.id.clone();
    h.browser.set_handler(move |req| {
        let mut resp = default_browser_response(req);
        if req.account_id == blocked_id && req.operation == BrowserOperation::EnvironmentPreflight {
            resp.ok = false;
            resp.preflight_probe = None;
            resp.error = Some(BrowserRunnerError {
                code: RunnerErrorCode::BrowserUnavailable,
                message: "test preflight unavailable".to_string(),
                screenshot_path: None,
            });
        }
        resp
    });

    h.tick_scheduler().await;
    let waiting = h.delivery(&blocked_delivery.id).await;
    assert_eq!(waiting.status, DraftDeliveryStatus::Scheduled);
    assert_eq!(waiting.attempt_count, 0);
    assert!(waiting.scheduled_at > h.clock.now());
    h.tick_scheduler().await;
    assert_eq!(
        h.delivery(&healthy_delivery.id).await.status,
        DraftDeliveryStatus::Delivered
    );

    let blocked_id = blocked.id.clone();
    h.browser.set_handler(move |req| {
        let mut resp = default_browser_response(req);
        if req.account_id == blocked_id && req.operation == BrowserOperation::EnvironmentPreflight {
            resp.preflight_probe.as_mut().unwrap().proxy_reachable = false;
        }
        resp
    });
    let preflight_url = format!("/api/v1/accounts/{}/preflight", blocked.id);
    let failure: EnvironmentPreflightReport = h
        .json_req(Method::POST, &preflight_url, None, StatusCode::OK)
        .await;
    assert_eq!(failure.status, EnvironmentPreflightStatus::Fail);
    h.clock.advance(Duration::minutes(2));

    let events_before: Vec<AuditEvent> = h
        .json_req(Method::GET, "/api/v1/audit-events", None, StatusCode::OK)
        .await;
    h.tick_scheduler().await;
    h.tick_scheduler().await;
    let events_after: Vec<AuditEvent> = h
        .json_req(Method::GET, "/api/v1/audit-events", None, StatusCode::OK)
        .await;
    let blocked_events = |events: &[AuditEvent]| {
        events
            .iter()
            .filter(|event| {
                event.entity_id == blocked_delivery.id
                    && event.event_type == "delivery_blocked_by_preflight"
            })
            .count()
    };
    assert_eq!(
        blocked_events(&events_after),
        blocked_events(&events_before) + 1
    );
    assert_eq!(h.delivery(&blocked_delivery.id).await.attempt_count, 0);

    h.browser.set_handler(default_browser_response);
    let passing: EnvironmentPreflightReport = h
        .json_req(Method::POST, &preflight_url, None, StatusCode::OK)
        .await;
    assert_ne!(passing.status, EnvironmentPreflightStatus::Fail);
    h.tick_scheduler().await;
    assert_eq!(
        h.delivery(&blocked_delivery.id).await.status,
        DraftDeliveryStatus::Delivered
    );
}
