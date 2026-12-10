use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use account_control_core::clock::Clock;
use account_control_core::domain::{
    Brief, BriefDetailResponse, BrowserOperation, BrowserRunnerError, BrowserRunnerResponse,
    ChannelAccount, ChannelAccountStatus, DraftDelivery, DraftDeliveryStatus, ReconcileStatus,
    RunnerErrorCode, SchedulerTickReport,
};
use account_control_core::store::Store;
use account_control_core::vault::SecretVault;
use axum::http::{Method, StatusCode};
use chrono::Duration;
use serde_json::{json, Value};

use super::{default_browser_response, TestHarness};

async fn queue_delivery(h: &TestHarness) -> DraftDelivery {
    let (_, _, account) = h
        .setup_account(
            "对账并发",
            "checklist",
            "#E11D48",
            18095,
            "Reconciliation race",
        )
        .await;
    let brief: Brief = h
        .json_req(
            Method::POST,
            "/api/v1/briefs",
            Some(json!({
                "title": "交付对账并发",
                "topic_instruction": "验证交付对账结果不会跨尝试写入",
                "target_account_ids": [account.id]
            })),
            StatusCode::CREATED,
        )
        .await;
    let detail: BriefDetailResponse = h
        .json_req(
            Method::GET,
            &format!("/api/v1/briefs/{}", brief.id),
            None,
            StatusCode::OK,
        )
        .await;
    let delivery = h
        .json_req(
            Method::POST,
            &format!("/api/v1/variants/{}/approve", detail.variants[0].id),
            Some(json!({})),
            StatusCode::OK,
        )
        .await;
    h.clock.advance(Duration::minutes(2));
    delivery
}

async fn tick(h: &TestHarness) {
    let _: SchedulerTickReport = h
        .json_req(
            Method::POST,
            "/api/v1/scheduler/tick",
            Some(json!({})),
            StatusCode::OK,
        )
        .await;
}

async fn delivery(h: &TestHarness) -> DraftDelivery {
    let deliveries: Vec<DraftDelivery> = h
        .json_req(Method::GET, "/api/v1/deliveries", None, StatusCode::OK)
        .await;
    assert_eq!(deliveries.len(), 1);
    deliveries.into_iter().next().unwrap()
}

fn runner_failure(code: RunnerErrorCode, message: &str) -> BrowserRunnerResponse {
    BrowserRunnerResponse {
        ok: false,
        updated_storage_state: None,
        remote_draft_id: None,
        reconcile_status: None,
        canary_checks: None,
        preflight_probe: None,
        error: Some(BrowserRunnerError {
            code,
            message: message.to_string(),
            screenshot_path: None,
        }),
    }
}

fn interrupted_submit() -> BrowserRunnerResponse {
    runner_failure(
        RunnerErrorCode::SubmitAmbiguous,
        "connection dropped before save confirmation",
    )
}

fn probe_response(status: ReconcileStatus) -> BrowserRunnerResponse {
    BrowserRunnerResponse {
        ok: true,
        updated_storage_state: None,
        remote_draft_id: (status == ReconcileStatus::Found).then(|| "stored-draft".to_string()),
        reconcile_status: Some(status),
        canary_checks: None,
        preflight_probe: None,
        error: None,
    }
}

async fn wait_for_paused_response(started: &tokio::sync::Notify) {
    tokio::time::timeout(std::time::Duration::from_secs(5), started.notified())
        .await
        .expect("browser response ready");
}

#[tokio::test]
async fn stale_absent_probe_cannot_retry_a_new_ambiguous_submission() {
    let h = TestHarness::new().await;
    let queued = queue_delivery(&h).await;
    let submits = Arc::new(AtomicUsize::new(0));
    h.browser.set_handler({
        let submits = submits.clone();
        move |req| match req.operation {
            BrowserOperation::UploadAndSaveDraft => {
                let mut response = interrupted_submit();
                if submits.fetch_add(1, Ordering::SeqCst) == 1 {
                    response.updated_storage_state = Some(json!({ "probe_session": "new-submit" }));
                }
                response
            }
            BrowserOperation::ReconcileDraft if submits.load(Ordering::SeqCst) >= 2 => {
                probe_response(ReconcileStatus::Found)
            }
            BrowserOperation::ReconcileDraft => {
                let mut response = probe_response(ReconcileStatus::Absent);
                response.updated_storage_state =
                    Some(json!({ "probe_session": "previous-attempt" }));
                response
            }
            _ => default_browser_response(req),
        }
    });
    tick(&h).await;
    let first_attempt = delivery(&h).await;
    assert_eq!(first_attempt.status, DraftDeliveryStatus::Ambiguous);
    assert_eq!(first_attempt.attempt_count, 1);

    let (started, resume) = h
        .browser
        .pause_once(BrowserOperation::ReconcileDraft, &queued.account_id);
    let uri = format!("/api/v1/deliveries/{}/reconcile", queued.id);
    let manual_probe = h.request(Method::POST, &uri, Some(json!({})));
    let automatic_retry = async {
        wait_for_paused_response(&started).await;
        tick(&h).await;
        assert_eq!(delivery(&h).await.status, DraftDeliveryStatus::Scheduled);
        h.clock.advance(Duration::minutes(10));
        tick(&h).await;
        let second_attempt = delivery(&h).await;
        assert_eq!(second_attempt.status, DraftDeliveryStatus::Ambiguous);
        assert_eq!(second_attempt.attempt_count, 2);
        resume.notify_one();
    };
    let ((status, body), ()) = tokio::join!(manual_probe, automatic_retry);

    h.clock.advance(Duration::minutes(10));
    tick(&h).await;
    assert_eq!(
        submits.load(Ordering::SeqCst),
        2,
        "the old Absent response must not cause a third submit after a remote draft was saved"
    );
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(
        serde_json::from_slice::<Value>(&body).unwrap()["code"],
        "conflict"
    );
    let delivered = delivery(&h).await;
    assert_eq!(delivered.status, DraftDeliveryStatus::Delivered);
    assert_eq!(delivered.remote_draft_id.as_deref(), Some("stored-draft"));
    let calls = h.browser.calls();
    let fresh_probe = calls.last().unwrap();
    assert_eq!(fresh_probe.operation, BrowserOperation::ReconcileDraft);
    assert_eq!(
        fresh_probe.storage_state,
        Some(json!({ "probe_session": "new-submit" }))
    );
}

#[tokio::test]
async fn stale_probe_and_manual_reschedule_cannot_release_an_active_lease() {
    let h = TestHarness::new().await;
    let queued = queue_delivery(&h).await;
    h.browser.set_handler(|req| match req.operation {
        BrowserOperation::UploadAndSaveDraft => interrupted_submit(),
        BrowserOperation::ReconcileDraft => probe_response(ReconcileStatus::Absent),
        _ => default_browser_response(req),
    });
    tick(&h).await;
    assert_eq!(delivery(&h).await.status, DraftDeliveryStatus::Ambiguous);

    let (started, resume) = h
        .browser
        .pause_once(BrowserOperation::ReconcileDraft, &queued.account_id);
    let uri = format!("/api/v1/deliveries/{}/reconcile", queued.id);
    let manual_probe = h.request(Method::POST, &uri, Some(json!({})));
    let store = Store::open(&h.db_path, SecretVault::from_raw_bytes([0x42; 32])).unwrap();
    let acquire_new_lease = async {
        wait_for_paused_response(&started).await;
        tick(&h).await;
        let now = h.clock.advance(Duration::minutes(10));
        let leased = store
            .acquire_due_delivery_leases_fenced(now, "second-worker", 180, 2, 10)
            .unwrap();
        assert_eq!(leased.len(), 1);
        resume.notify_one();
        leased.into_iter().next().unwrap()
    };
    let ((status, _), lease) = tokio::join!(manual_probe, acquire_new_lease);
    assert_eq!(delivery(&h).await.status, DraftDeliveryStatus::Leased);
    assert_eq!(status, StatusCode::CONFLICT);

    let (status, _) = h
        .request(
            Method::POST,
            &uri,
            Some(json!({ "resolution": "mark_absent_retry" })),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(delivery(&h).await.status, DraftDeliveryStatus::Leased);

    for next in [
        DraftDeliveryStatus::Uploading,
        DraftDeliveryStatus::Submitting,
    ] {
        store
            .transition_delivery_fenced(
                &queued.id,
                next,
                None,
                next == DraftDeliveryStatus::Submitting,
                false,
                None,
                None,
                false,
                Some(&lease.lease_token),
                h.clock.now(),
            )
            .unwrap();
    }
    for decision in [
        json!({ "resolution": "mark_delivered", "remote_draft_id": "unchecked-draft" }),
        json!({ "resolution": "mark_failed" }),
    ] {
        let (status, _) = h.request(Method::POST, &uri, Some(decision)).await;
        assert_eq!(status, StatusCode::CONFLICT);
    }
    assert_eq!(delivery(&h).await.status, DraftDeliveryStatus::Submitting);
}

#[tokio::test]
async fn concurrent_indeterminate_probes_do_not_apply_to_the_same_reconciliation_snapshot() {
    let h = TestHarness::new_with_config(|cfg| cfg.max_reconcile_attempts = 2).await;
    let queued = queue_delivery(&h).await;
    h.browser.set_handler(|req| match req.operation {
        BrowserOperation::UploadAndSaveDraft => interrupted_submit(),
        BrowserOperation::ReconcileDraft => probe_response(ReconcileStatus::Indeterminate),
        _ => default_browser_response(req),
    });
    tick(&h).await;
    assert_eq!(delivery(&h).await.status, DraftDeliveryStatus::Ambiguous);

    let (started, resume) = h
        .browser
        .pause_once(BrowserOperation::ReconcileDraft, &queued.account_id);
    let uri = format!("/api/v1/deliveries/{}/reconcile", queued.id);
    let manual_probe = h.request(Method::POST, &uri, Some(json!({})));
    let automatic_probe = async {
        wait_for_paused_response(&started).await;
        tick(&h).await;
        resume.notify_one();
    };
    let ((status, _), ()) = tokio::join!(manual_probe, automatic_probe);
    let once = delivery(&h).await;
    assert_eq!(once.status, DraftDeliveryStatus::Ambiguous);
    assert_eq!(once.reconcile_attempts, 1);
    assert_eq!(status, StatusCode::CONFLICT);

    tick(&h).await;
    let twice = delivery(&h).await;
    assert_eq!(twice.status, DraftDeliveryStatus::NeedsManualReconciliation);
    assert_eq!(twice.reconcile_attempts, 2);
}

#[tokio::test]
async fn stale_quarantine_probe_cannot_quarantine_after_another_probe_has_advanced_the_delivery() {
    let h = TestHarness::new().await;
    let queued = queue_delivery(&h).await;
    let calls = AtomicUsize::new(0);
    h.browser.set_handler(move |req| match req.operation {
        BrowserOperation::UploadAndSaveDraft => interrupted_submit(),
        BrowserOperation::ReconcileDraft if calls.fetch_add(1, Ordering::SeqCst) == 1 => {
            probe_response(ReconcileStatus::Indeterminate)
        }
        BrowserOperation::ReconcileDraft => runner_failure(
            RunnerErrorCode::AuthExpired,
            "session expired in draft probe",
        ),
        _ => default_browser_response(req),
    });
    tick(&h).await;

    let (started, resume) = h
        .browser
        .pause_once(BrowserOperation::ReconcileDraft, &queued.account_id);
    let uri = format!("/api/v1/deliveries/{}/reconcile", queued.id);
    let stale_probe = h.request(Method::POST, &uri, Some(json!({})));
    let current_probe = async {
        wait_for_paused_response(&started).await;
        tick(&h).await;
        resume.notify_one();
    };
    let ((status, _), ()) = tokio::join!(stale_probe, current_probe);
    let accounts: Vec<ChannelAccount> = h
        .json_req(Method::GET, "/api/v1/accounts", None, StatusCode::OK)
        .await;
    assert_eq!(accounts[0].status, ChannelAccountStatus::Active);
    assert_eq!(status, StatusCode::CONFLICT);

    let unresolved: DraftDelivery = h
        .json_req(Method::POST, &uri, Some(json!({})), StatusCode::OK)
        .await;
    assert_eq!(unresolved.status, DraftDeliveryStatus::Ambiguous);
    assert_eq!(unresolved.reconcile_attempts, 1);
    let accounts: Vec<ChannelAccount> = h
        .json_req(Method::GET, "/api/v1/accounts", None, StatusCode::OK)
        .await;
    assert_eq!(accounts[0].status, ChannelAccountStatus::Quarantined);
}
