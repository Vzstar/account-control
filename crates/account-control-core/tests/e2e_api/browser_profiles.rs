use super::*;

#[tokio::test]
async fn external_profile_requests_wait_without_occupying_unrelated_browser_slots() {
    let h = TestHarness::new().await;
    let (persona, _, _) = h
        .setup_account("并发测试人设", "checklist", "#E11D48", 18111, "Builtin Account")
        .await;
    let create_external_account = |profile_id: &str| {
        h.json_req::<ChannelAccount>(
            Method::POST,
            "/api/v1/accounts",
            Some(json!({
                "persona_id": persona.id,
                "platform": "xiaohongshu",
                "display_name": profile_id,
                "execution_backend": "adspower",
                "external_profile_id": profile_id
            })),
            StatusCode::CREATED,
        )
    };
    let shared = create_external_account("shared-profile").await;
    let unrelated = create_external_account("unrelated-profile").await;
    let preflight_url = format!("/api/v1/accounts/{}/preflight", shared.id);
    let same_profile_url = format!("/api/v1/accounts/{}/canary", shared.id);
    let other_profile_url = format!("/api/v1/accounts/{}/canary", unrelated.id);
    let (started, resume) = h
        .browser
        .pause_once(BrowserOperation::EnvironmentPreflight, &shared.id);

    let preflight = h.request(Method::POST, &preflight_url, None);
    tokio::pin!(preflight);
    let test_timeout = std::time::Duration::from_secs(5);
    tokio::select! {
        response = &mut preflight => panic!("preflight completed before its runner resumed: {}", response.0),
        observation = tokio::time::timeout(test_timeout, started.notified()) => {
            observation.expect("preflight began executing");
        }
    }

    let mut queued = Box::pin(h.request(Method::POST, &same_profile_url, None));
    tokio::select! {
        biased;
        response = &mut queued => panic!("same profile executed while preflight was active: {}", response.0),
        () = std::future::ready(()) => {}
    }
    let (status, _) = tokio::time::timeout(
        test_timeout,
        h.request(Method::POST, &other_profile_url, None),
    )
    .await
    .expect("a free browser slot is available for an unrelated profile");
    assert_eq!(status, StatusCode::OK);

    drop(queued);
    resume.notify_one();
    let (canary_result, preflight_result) = tokio::time::timeout(test_timeout, async {
        tokio::join!(
            biased;
            h.request(Method::POST, &same_profile_url, None),
            preflight
        )
    })
    .await
    .expect("the cancelled request released its place in the queue");
    assert_eq!(preflight_result.0, StatusCode::OK);
    assert_eq!(canary_result.0, StatusCode::OK);
    let shared_operations: Vec<_> = h
        .browser
        .calls()
        .into_iter()
        .filter(|call| call.account_id == shared.id)
        .map(|call| call.operation)
        .collect();
    assert_eq!(
        shared_operations,
        [
            BrowserOperation::EnvironmentPreflight,
            BrowserOperation::VerifySession,
        ]
    );
}
