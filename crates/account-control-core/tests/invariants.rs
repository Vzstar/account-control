use account_control_core::domain::{
    build_idempotency_key, AccountVariantPayload, BriefStatus, BrowserDraftPayload,
    BrowserOperation, BrowserProxyConfig, BrowserRunnerRequest, CanonicalAsset, CardKind, CardSpec,
    ChannelAccountStatus, DraftDeliveryStatus, Platform, ProxyScheme, ReconcileStatus,
    RunnerErrorCode, TemplateId, VariantStatus,
};
use account_control_core::gates::{
    default_prohibited_rules, evaluate_compliance_gate, DeduplicationThresholds, XHS_CARD_HEIGHT,
    XHS_CARD_WIDTH, XHS_MAX_BODY_CHARS, XHS_MAX_CARDS, XHS_MAX_HASHTAGS, XHS_MAX_TITLE_CHARS,
    XHS_MIN_CARDS, XHS_MIN_HASHTAGS,
};
use account_control_core::store::Store;
use account_control_core::vault::SecretVault;
use rusqlite::Connection;
use serde_json::Value;
use tempfile::TempDir;

#[test]
fn adr0002_draft_only_operations_and_mandatory_ai_disclosure() {
    let ops = [
        (BrowserOperation::VerifySession, "verify_session"),
        (BrowserOperation::UploadAndSaveDraft, "upload_and_save_draft"),
        (BrowserOperation::ReconcileDraft, "reconcile_draft"),
        (
            BrowserOperation::OpenInteractiveSession,
            "open_interactive_session",
        ),
    ];
    for (op, expected) in ops {
        let serialized = serde_json::to_value(op).unwrap();
        assert_eq!(serialized, Value::String(expected.to_string()));
        assert!(
            !expected.contains("publish"),
            "Phase 1 must remain draft-first (ADR-0002)"
        );
    }

    let payload = AccountVariantPayload {
        title: "安全草稿合规测试标题".to_string(),
        body: "正文内容满足字数要求且不含违禁词。".to_string(),
        hashtags: vec!["效率".to_string(), "笔记".to_string()],
        template_id: TemplateId::Checklist,
        cards: vec![
            CardSpec {
                kind: CardKind::Cover,
                heading: "封面".to_string(),
                bullets: vec![],
                body: "副标题".to_string(),
                footer: "页脚".to_string(),
                image_path: None,
            },
            CardSpec {
                kind: CardKind::Body,
                heading: "要点一".to_string(),
                bullets: vec!["细节".to_string()],
                body: "说明".to_string(),
                footer: "01".to_string(),
                image_path: None,
            },
            CardSpec {
                kind: CardKind::Body,
                heading: "要点二".to_string(),
                bullets: vec!["细节".to_string()],
                body: "说明".to_string(),
                footer: "02".to_string(),
                image_path: None,
            },
            CardSpec {
                kind: CardKind::Body,
                heading: "要点三".to_string(),
                bullets: vec!["细节".to_string()],
                body: "说明".to_string(),
                footer: "03".to_string(),
                image_path: None,
            },
        ],
    };

    let rules = default_prohibited_rules();
    let denied = evaluate_compliance_gate(&payload, false, &[], &rules);
    assert!(!denied.passed);
    assert!(denied
        .violations
        .iter()
        .any(|v| v.rule == "mandatory_ai_disclosure"));

    let allowed = evaluate_compliance_gate(&payload, true, &[], &rules);
    assert!(allowed.passed, "expected pass, got {:?}", allowed.violations);
}

#[test]
fn adr0003_delivery_state_machine_enforces_reconcile_before_retry() {
    use DraftDeliveryStatus::*;

    // Forbidden direct retry / skip-reconciliation transitions
    let forbidden = [
        (Submitting, Leased),
        (Submitting, Uploading),
        (Ambiguous, Leased),
        (Ambiguous, Uploading),
        (Ambiguous, Submitting),
        (Ambiguous, FailedPermanent),
        (Delivered, Scheduled),
        (Delivered, Ambiguous),
        (Delivered, FailedPermanent),
        (FailedPermanent, Scheduled),
        (FailedPermanent, Ambiguous),
        (Scheduled, Submitting),
        (Scheduled, Delivered),
    ];
    for (from, to) in forbidden {
        assert!(
            from.transition_to(to).is_err(),
            "transition {} -> {} must be rejected",
            from.as_str(),
            to.as_str()
        );
    }

    // Required reconciliation path (Submitting must never jump directly back to Scheduled)
    assert!(Submitting.transition_to(Scheduled).is_err());
    assert!(Submitting.transition_to(Ambiguous).is_ok());
    assert!(Ambiguous.transition_to(Delivered).is_ok());
    assert!(Ambiguous.transition_to(Scheduled).is_ok());
    assert!(Ambiguous.transition_to(NeedsManualReconciliation).is_ok());
    assert!(NeedsManualReconciliation.transition_to(Delivered).is_ok());
    assert!(NeedsManualReconciliation.transition_to(Scheduled).is_ok());
    assert!(NeedsManualReconciliation
        .transition_to(FailedPermanent)
        .is_ok());
}

#[test]
fn adr0003_channel_account_quarantine_and_terminal_archived_invariants() {
    use ChannelAccountStatus::*;

    assert!(PendingAuth.transition_to(Active).is_ok());
    assert!(Active.transition_to(Quarantined).is_ok());
    assert!(Quarantined.transition_to(Active).is_ok());
    assert!(PendingAuth.transition_to(Quarantined).is_err());

    for target in [PendingAuth, Active, Quarantined, Archived] {
        assert!(
            Archived.transition_to(target).is_err(),
            "archived account must never transition to {}",
            target.as_str()
        );
    }

    assert!(RunnerErrorCode::AuthExpired.triggers_quarantine());
    assert!(RunnerErrorCode::CaptchaRequired.triggers_quarantine());
    assert!(RunnerErrorCode::AccountRisk.triggers_quarantine());
    assert!(!RunnerErrorCode::TransientNetwork.triggers_quarantine());
    assert!(!RunnerErrorCode::SubmitAmbiguous.triggers_quarantine());
    assert!(!RunnerErrorCode::SelectorBroken.triggers_quarantine());
    assert!(!RunnerErrorCode::InvalidInput.triggers_quarantine());
}

#[test]
fn adr0005_and_spike2_vault_redaction_and_sqlite_wal_durability() {
    let key_bytes = [0xAB_u8; 32];
    let vault = SecretVault::from_raw_bytes(key_bytes);
    let debug_str = format!("{vault:?}");
    assert!(debug_str.contains("[REDACTED]"));
    assert!(!debug_str.contains("abab"));
    assert!(!debug_str.contains("171"));

    let dir = TempDir::new().unwrap();
    let db_path = dir.path().join("durability.db");
    let _store = Store::open(&db_path, vault).unwrap();

    let conn = Connection::open(&db_path).unwrap();
    let journal_mode: String = conn
        .query_row("PRAGMA journal_mode;", [], |r| r.get(0))
        .unwrap();
    assert_eq!(journal_mode.to_ascii_lowercase(), "wal");

    // Verify unique partial indexes enforcing ADR-0003 exclusive proxy & single dev_direct
    let mut stmt = conn
        .prepare("SELECT name FROM sqlite_master WHERE type = 'index'")
        .unwrap();
    let indexes: Vec<String> = stmt
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert!(indexes.iter().any(|n| n == "idx_unique_active_proxy"));
    assert!(indexes.iter().any(|n| n == "idx_unique_dev_direct"));
}

#[test]
fn spike4_and_xhs_contract_constants_and_schema_bounds() {
    assert_eq!(XHS_CARD_WIDTH, 1080);
    assert_eq!(XHS_CARD_HEIGHT, 1440);
    assert_eq!(XHS_MAX_TITLE_CHARS, 20);
    assert_eq!(XHS_MAX_BODY_CHARS, 1000);
    assert_eq!(XHS_MIN_HASHTAGS, 1);
    assert_eq!(XHS_MAX_HASHTAGS, 10);
    assert_eq!(XHS_MIN_CARDS, 4);
    assert_eq!(XHS_MAX_CARDS, 9);

    let thresholds = DeduplicationThresholds::default();
    assert!((thresholds.max_sibling_cosine - 0.75).abs() < f32::EPSILON);
    assert!((thresholds.max_history_cosine - 0.78).abs() < f32::EPSILON);
    assert_eq!(thresholds.min_phash_hamming, 8);

    assert_eq!(
        build_idempotency_key("a1", "r2", 3),
        "acct_a1:rend_r2:v3"
    );

    let valid = CanonicalAsset {
        core_angle: "这是一段超过十个字符的核心切入角度说明".to_string(),
        headline: "四字以上主标题".to_string(),
        key_points: vec!["一".into(), "二".into(), "三".into()],
        body_outline: "大纲内容".to_string(),
        suggested_hashtags: vec!["标签一".into(), "标签二".into(), "标签三".into()],
        target_card_count: 4,
    };
    assert!(valid.validate().is_ok());

    let mut bad = valid.clone();
    bad.core_angle = "太短".to_string();
    assert!(bad.validate().is_err());

    let mut bad_cards = valid.clone();
    bad_cards.target_card_count = 3;
    assert!(bad_cards.validate().is_err());
}

#[test]
fn wire_contract_json_round_trip_invariants() {
    let req = BrowserRunnerRequest {
        operation: BrowserOperation::UploadAndSaveDraft,
        account_id: "550e8400-e29b-41d4-a716-446655440000".to_string(),
        platform: Platform::Xiaohongshu,
        execution_backend: account_control_core::domain::ExecutionBackend::BuiltinBrowser,
        external_profile_id: None,
        backend_api_url: None,
        browser_executable_path: None,
        engine: "playwright".to_string(),
        transport: "dom".to_string(),
        base_url: "https://creator.xiaohongshu.com".to_string(),
        proxy: Some(BrowserProxyConfig {
            scheme: ProxyScheme::Http,
            host: "127.0.0.1".to_string(),
            port: 8080,
            username: Some("u".to_string()),
            password: Some("p".to_string()),
        }),
        storage_state: Some(serde_json::json!({"cookies": []})),
        payload: Some(BrowserDraftPayload {
            idempotency_key: "acct_1:rend_1:v1".to_string(),
            title: "测试标题".to_string(),
            body: "正文".to_string(),
            hashtags: vec!["效率".to_string()],
            image_paths: vec!["/tmp/card-01.png".to_string()],
            ai_disclosure_enabled: true,
        }),
        adapter_pack: None,
        egress_probe_url: None,
        timeout_ms: None,
    };
    let json_val = serde_json::to_value(&req).unwrap();
    assert_eq!(json_val["operation"], "upload_and_save_draft");
    assert_eq!(json_val["platform"], "xiaohongshu");
    assert_eq!(json_val["proxy"]["scheme"], "http");
    assert_eq!(json_val["payload"]["ai_disclosure_enabled"], true);

    assert_eq!(BriefStatus::Submitted.as_str(), "submitted");
    assert_eq!(VariantStatus::HumanReviewPending.as_str(), "human_review_pending");
    assert_eq!(
        serde_json::to_value(ReconcileStatus::Indeterminate).unwrap(),
        "indeterminate"
    );
}

#[test]
fn sqlite_immediate_tx_enforces_exclusive_proxy_under_multi_connection_race() {
    use account_control_core::domain::{
        CreateChannelAccountRequest, CreatePersonaRequest, CreateProxyRequest, PersonaStyleConfig,
    };
    use chrono::Utc;
    use std::sync::{Arc, Barrier};

    let dir = TempDir::new().unwrap();
    let db_path = dir.path().join("race.db");
    let vault = SecretVault::from_raw_bytes([0x33_u8; 32]);
    let seed = Store::open(&db_path, vault.clone()).unwrap();
    let now = Utc::now();

    let persona = seed
        .create_persona(
            CreatePersonaRequest {
                name: "RacePersona".to_string(),
                topic_positioning: "tech".to_string(),
                tone_of_voice: "calm".to_string(),
                default_template_id: TemplateId::Checklist,
                style_config: PersonaStyleConfig::default(),
            },
            now,
        )
        .unwrap();
    let proxy = seed
        .create_proxy(
            CreateProxyRequest {
                label: "SharedContested".to_string(),
                scheme: ProxyScheme::Http,
                host: "203.0.113.50".to_string(),
                port: 8080,
                username: None,
                password: None,
            },
            now,
        )
        .unwrap();

    let threads = 6usize;
    let barrier = Arc::new(Barrier::new(threads));
    let mut handles = Vec::new();
    for idx in 0..threads {
        let db = db_path.clone();
        let v = vault.clone();
        let pid = persona.id.clone();
        let px = proxy.id.clone();
        let b = barrier.clone();
        handles.push(std::thread::spawn(move || {
            let store = Store::open(&db, v).unwrap();
            b.wait();
            store.create_account(
                CreateChannelAccountRequest {
                    persona_id: pid,
                    platform: Platform::Xiaohongshu,
                    display_name: format!("RaceAcct-{idx}"),
                    execution_backend: account_control_core::domain::ExecutionBackend::BuiltinBrowser,
                    external_profile_id: None,
                    proxy_endpoint_id: Some(px),
                    is_dev_direct: false,
                },
                Utc::now(),
            )
        }));
    }

    let mut ok_count = 0usize;
    let mut conflict_count = 0usize;
    for h in handles {
        match h.join().unwrap() {
            Ok(_) => ok_count += 1,
            Err(account_control_core::error::CoreError::Conflict(_)) => conflict_count += 1,
            Err(other) => panic!("unexpected non-conflict error under contention: {other}"),
        }
    }
    assert_eq!(ok_count, 1, "strictly one account may bind exclusive proxy");
    assert_eq!(conflict_count, threads - 1);
}

#[test]
fn phase15_split_custody_and_concurrent_external_profile_id_race() {
    use account_control_core::domain::{
        CreateChannelAccountRequest, CreatePersonaRequest, ExecutionBackend, PersonaStyleConfig,
    };
    use chrono::Utc;
    use std::sync::{Arc, Barrier};

    let dir = TempDir::new().unwrap();
    let db_path = dir.path().join("ext_race.db");
    let vault = SecretVault::from_raw_bytes([0x44_u8; 32]);
    let seed = Store::open(&db_path, vault.clone()).unwrap();
    let now = Utc::now();

    let persona = seed
        .create_persona(
            CreatePersonaRequest {
                name: "AntidetectPersona".to_string(),
                topic_positioning: "matrix".to_string(),
                tone_of_voice: "direct".to_string(),
                default_template_id: TemplateId::Headline,
                style_config: PersonaStyleConfig::default(),
            },
            now,
        )
        .unwrap();

    // Split custody validation checks:
    // 1. adspower without external_profile_id -> Validation error
    let missing_ext = seed.create_account(
        CreateChannelAccountRequest {
            persona_id: persona.id.clone(),
            platform: Platform::Xiaohongshu,
            display_name: "MissingExt".to_string(),
            execution_backend: ExecutionBackend::Adspower,
            external_profile_id: None,
            proxy_endpoint_id: None,
            is_dev_direct: false,
        },
        now,
    );
    assert!(matches!(
        missing_ext,
        Err(account_control_core::error::CoreError::Validation(_))
    ));

    // 2. bitbrowser with is_dev_direct=true -> Validation error
    let dev_ext = seed.create_account(
        CreateChannelAccountRequest {
            persona_id: persona.id.clone(),
            platform: Platform::Xiaohongshu,
            display_name: "DevExt".to_string(),
            execution_backend: ExecutionBackend::Bitbrowser,
            external_profile_id: Some("bit-001".to_string()),
            proxy_endpoint_id: None,
            is_dev_direct: true,
        },
        now,
    );
    assert!(matches!(
        dev_ext,
        Err(account_control_core::error::CoreError::Validation(_))
    ));

    // 3. builtin_browser with external_profile_id -> Validation error
    let builtin_ext = seed.create_account(
        CreateChannelAccountRequest {
            persona_id: persona.id.clone(),
            platform: Platform::Xiaohongshu,
            display_name: "BuiltinExt".to_string(),
            execution_backend: ExecutionBackend::BuiltinBrowser,
            external_profile_id: Some("should-fail".to_string()),
            proxy_endpoint_id: None,
            is_dev_direct: true,
        },
        now,
    );
    assert!(matches!(
        builtin_ext,
        Err(account_control_core::error::CoreError::Validation(_))
    ));

    // 4. Multi-connection concurrent race on the same (adspower, "ads-profile-99"): strictly 1 wins!
    let threads = 6usize;
    let barrier = Arc::new(Barrier::new(threads));
    let mut handles = Vec::new();
    for idx in 0..threads {
        let db = db_path.clone();
        let v = vault.clone();
        let pid = persona.id.clone();
        let b = barrier.clone();
        handles.push(std::thread::spawn(move || {
            let store = Store::open(&db, v).unwrap();
            b.wait();
            store.create_account(
                CreateChannelAccountRequest {
                    persona_id: pid,
                    platform: Platform::Xiaohongshu,
                    display_name: format!("AdsRace-{idx}"),
                    execution_backend: ExecutionBackend::Adspower,
                    external_profile_id: Some("ads-profile-99".to_string()),
                    proxy_endpoint_id: None,
                    is_dev_direct: false,
                },
                Utc::now(),
            )
        }));
    }

    let mut ok_count = 0usize;
    let mut conflict_count = 0usize;
    for h in handles {
        match h.join().unwrap() {
            Ok(acct) => {
                assert_eq!(acct.execution_backend, ExecutionBackend::Adspower);
                assert_eq!(acct.external_profile_id.as_deref(), Some("ads-profile-99"));
                assert!(acct.proxy_endpoint_id.is_none());
                ok_count += 1;
            }
            Err(account_control_core::error::CoreError::Conflict(_)) => conflict_count += 1,
            Err(other) => panic!("unexpected non-conflict error: {other}"),
        }
    }
    assert_eq!(ok_count, 1, "strictly one account may bind (adspower, ads-profile-99)");
    assert_eq!(conflict_count, threads - 1);

    // 5. Same external_profile_id on a DIFFERENT backend (bitbrowser) is allowed!
    let bit_acct = seed
        .create_account(
            CreateChannelAccountRequest {
                persona_id: persona.id.clone(),
                platform: Platform::Xiaohongshu,
                display_name: "BitSameIdOk".to_string(),
                execution_backend: ExecutionBackend::Bitbrowser,
                external_profile_id: Some("ads-profile-99".to_string()),
                proxy_endpoint_id: None,
                is_dev_direct: false,
            },
            now,
        )
        .unwrap();
    assert_eq!(bit_acct.execution_backend, ExecutionBackend::Bitbrowser);
}

#[test]
fn phase15_preflight_all_5_hard_blockers_and_4_soft_warnings() {
    use account_control_core::domain::{
        ChannelAccount, EnvironmentPreflightProbeOutput, EnvironmentPreflightStatus,
        ExecutionBackend, PreflightSeverity,
    };
    use account_control_core::preflight::{
        evaluate_environment_preflight, EnvironmentPreflightInput, SiblingPreflightSnapshot,
    };
    use chrono::Utc;

    let now = Utc::now();
    let make_account = |id: &str, backend: ExecutionBackend, dev_direct: bool| ChannelAccount {
        id: id.to_string(),
        persona_id: "p1".to_string(),
        platform: Platform::Xiaohongshu,
        display_name: format!("Acct-{id}"),
        status: ChannelAccountStatus::Active,
        execution_backend: backend,
        external_profile_id: if backend.is_external_antidetect() {
            Some(format!("ext-{id}"))
        } else {
            None
        },
        proxy_endpoint_id: if backend == ExecutionBackend::BuiltinBrowser && !dev_direct {
            Some("px-1".to_string())
        } else {
            None
        },
        is_dev_direct: dev_direct,
        binding_revision: 0,
        quarantine_reason: None,
        last_canary_at: None,
        last_canary_ok: None,
        last_canary_details: None,
        last_preflight_at: None,
        last_preflight_status: None,
        last_preflight_report: None,
        created_at: now,
        updated_at: now,
    };

    let clean_probe = EnvironmentPreflightProbeOutput {
        proxy_reachable: true,
        proxy_error: None,
        proxy_latency_ms: Some(180),
        observed_egress_ip: Some("203.0.113.10".to_string()),
        observed_geo_country: Some("CN".to_string()),
        observed_geo_timezone: Some("Asia/Shanghai".to_string()),
        datacenter_ip: Some(false),
        webrtc_ips: vec!["192.168.1.5".to_string(), "203.0.113.10".to_string()],
        webdriver_detected: false,
        browser_timezone: Some("Asia/Shanghai".to_string()),
        browser_locale: Some("zh-CN".to_string()),
        fingerprint_hash: Some("fp-unique-1".to_string()),
    };

    let acct_builtin = make_account("a1", ExecutionBackend::BuiltinBrowser, false);
    let acct_adspower = make_account("a2", ExecutionBackend::Adspower, false);

    // Clean pass
    let pass_report = evaluate_environment_preflight(EnvironmentPreflightInput {
        account: &acct_builtin,
        probe: &clean_probe,
        sibling_accounts: &[],
        checked_at: now,
    });
    assert_eq!(pass_report.status, EnvironmentPreflightStatus::Pass);
    assert_eq!(pass_report.checks.len(), 9);
    assert!(pass_report.checks.iter().all(|c| c.severity == PreflightSeverity::Pass));

    for backend in [
        ExecutionBackend::BuiltinBrowser,
        ExecutionBackend::Adspower,
        ExecutionBackend::Bitbrowser,
    ] {
        let account = make_account("egress-required", backend, false);
        for ip in [
            None,
            Some(""),
            Some(" \t"),
            Some("999.0.0.1"),
            Some("fe80::1%eth0"),
        ] {
            let probe = EnvironmentPreflightProbeOutput {
                observed_egress_ip: ip.map(str::to_string),
                ..clean_probe.clone()
            };
            let report = evaluate_environment_preflight(EnvironmentPreflightInput {
                account: &account,
                probe: &probe,
                sibling_accounts: &[],
                checked_at: now,
            });
            assert_eq!(
                report.status,
                EnvironmentPreflightStatus::Fail,
                "{backend:?} {ip:?}"
            );
            assert!(report.observed_egress_ip.is_none(), "{backend:?} {ip:?}");
            let check = report
                .checks
                .iter()
                .find(|c| c.id == "egress_ip_uniqueness")
                .unwrap();
            assert_eq!(
                check.severity,
                PreflightSeverity::Fail,
                "{backend:?} {ip:?}"
            );
            assert!(!check.passed);
        }
    }

    let dev_account = make_account("developer", ExecutionBackend::BuiltinBrowser, true);
    let dev_report = evaluate_environment_preflight(EnvironmentPreflightInput {
        account: &dev_account,
        probe: &EnvironmentPreflightProbeOutput::default(),
        sibling_accounts: &[],
        checked_at: now,
    });
    assert_eq!(dev_report.status, EnvironmentPreflightStatus::Pass);
    assert!(dev_report.observed_egress_ip.is_none());

    let ipv6_probe = EnvironmentPreflightProbeOutput {
        proxy_reachable: true,
        observed_egress_ip: Some(" 2001:DB8::42 ".to_string()),
        ..EnvironmentPreflightProbeOutput::default()
    };
    let ipv6_report = evaluate_environment_preflight(EnvironmentPreflightInput {
        account: &acct_builtin,
        probe: &ipv6_probe,
        sibling_accounts: &[],
        checked_at: now,
    });
    assert_eq!(ipv6_report.status, EnvironmentPreflightStatus::Pass);
    assert_eq!(
        ipv6_report.observed_egress_ip.as_deref(),
        Some("2001:DB8::42")
    );

    // Hard Blocker 1: proxy_connectivity
    let mut p1 = clean_probe.clone();
    p1.proxy_reachable = false;
    p1.proxy_error = Some("407 Proxy Authentication Required".to_string());
    let r1 = evaluate_environment_preflight(EnvironmentPreflightInput {
        account: &acct_builtin,
        probe: &p1,
        sibling_accounts: &[],
        checked_at: now,
    });
    assert_eq!(r1.status, EnvironmentPreflightStatus::Fail);
    assert_eq!(
        r1.checks.iter().find(|c| c.id == "proxy_connectivity").unwrap().severity,
        PreflightSeverity::Fail
    );

    // Hard Blocker 2: egress_ip_uniqueness
    let sibling_same_ip = vec![SiblingPreflightSnapshot {
        account_id: "sibling-1".to_string(),
        display_name: "SiblingIP".to_string(),
        execution_backend: ExecutionBackend::BuiltinBrowser,
        is_dev_direct: false,
        last_egress_ip: Some("203.0.113.10".to_string()),
        last_fingerprint_hash: Some("fp-other".to_string()),
    }];
    let r2 = evaluate_environment_preflight(EnvironmentPreflightInput {
        account: &acct_builtin,
        probe: &clean_probe,
        sibling_accounts: &sibling_same_ip,
        checked_at: now,
    });
    assert_eq!(r2.status, EnvironmentPreflightStatus::Fail);
    assert_eq!(
        r2.checks.iter().find(|c| c.id == "egress_ip_uniqueness").unwrap().severity,
        PreflightSeverity::Fail
    );

    // Hard Blocker 3: webrtc_ip_leak
    let mut p3 = clean_probe.clone();
    p3.webrtc_ips = vec!["192.168.1.5".to_string(), "198.51.100.77".to_string()];
    let r3 = evaluate_environment_preflight(EnvironmentPreflightInput {
        account: &acct_builtin,
        probe: &p3,
        sibling_accounts: &[],
        checked_at: now,
    });
    assert_eq!(r3.status, EnvironmentPreflightStatus::Fail);
    assert_eq!(
        r3.checks.iter().find(|c| c.id == "webrtc_ip_leak").unwrap().severity,
        PreflightSeverity::Fail
    );

    // Hard Blocker 4: webdriver_flag
    let mut p4 = clean_probe.clone();
    p4.webdriver_detected = true;
    let r4 = evaluate_environment_preflight(EnvironmentPreflightInput {
        account: &acct_builtin,
        probe: &p4,
        sibling_accounts: &[],
        checked_at: now,
    });
    assert_eq!(r4.status, EnvironmentPreflightStatus::Fail);
    assert_eq!(
        r4.checks.iter().find(|c| c.id == "webdriver_flag").unwrap().severity,
        PreflightSeverity::Fail
    );

    // Hard Blocker 5: external_fingerprint_uniqueness
    let sibling_same_fp = vec![SiblingPreflightSnapshot {
        account_id: "sibling-2".to_string(),
        display_name: "SiblingFP".to_string(),
        execution_backend: ExecutionBackend::Adspower,
        is_dev_direct: false,
        last_egress_ip: Some("203.0.113.99".to_string()),
        last_fingerprint_hash: Some("fp-unique-1".to_string()),
    }];
    let r5 = evaluate_environment_preflight(EnvironmentPreflightInput {
        account: &acct_adspower,
        probe: &clean_probe,
        sibling_accounts: &sibling_same_fp,
        checked_at: now,
    });
    assert_eq!(r5.status, EnvironmentPreflightStatus::Fail);
    assert_eq!(
        r5.checks
            .iter()
            .find(|c| c.id == "external_fingerprint_uniqueness")
            .unwrap()
            .severity,
        PreflightSeverity::Fail
    );

    // Soft Warning 1: proxy_latency (> 1500ms)
    let mut w1 = clean_probe.clone();
    w1.proxy_latency_ms = Some(1850);
    let rw1 = evaluate_environment_preflight(EnvironmentPreflightInput {
        account: &acct_builtin,
        probe: &w1,
        sibling_accounts: &[],
        checked_at: now,
    });
    assert_eq!(rw1.status, EnvironmentPreflightStatus::Warn);
    assert_eq!(
        rw1.checks.iter().find(|c| c.id == "proxy_latency").unwrap().severity,
        PreflightSeverity::Warn
    );

    // Soft Warning 2: geo_timezone_locale_match
    let mut w2 = clean_probe.clone();
    w2.observed_geo_country = Some("US".to_string());
    w2.observed_geo_timezone = Some("America/Los_Angeles".to_string());
    let rw2 = evaluate_environment_preflight(EnvironmentPreflightInput {
        account: &acct_builtin,
        probe: &w2,
        sibling_accounts: &[],
        checked_at: now,
    });
    assert_eq!(rw2.status, EnvironmentPreflightStatus::Warn);
    assert_eq!(
        rw2.checks
            .iter()
            .find(|c| c.id == "geo_timezone_locale_match")
            .unwrap()
            .severity,
        PreflightSeverity::Warn
    );

    // Soft Warning 3: datacenter_ip_heuristic
    let mut w3 = clean_probe.clone();
    w3.datacenter_ip = Some(true);
    let rw3 = evaluate_environment_preflight(EnvironmentPreflightInput {
        account: &acct_builtin,
        probe: &w3,
        sibling_accounts: &[],
        checked_at: now,
    });
    assert_eq!(rw3.status, EnvironmentPreflightStatus::Warn);
    assert_eq!(
        rw3.checks
            .iter()
            .find(|c| c.id == "datacenter_ip_heuristic")
            .unwrap()
            .severity,
        PreflightSeverity::Warn
    );

    // Soft Warning 4: builtin_hardware_overlap (with adspower/bitbrowser upgrade hint)
    let sibling_builtin_fp = vec![SiblingPreflightSnapshot {
        account_id: "sibling-builtin".to_string(),
        display_name: "SiblingBuiltin".to_string(),
        execution_backend: ExecutionBackend::BuiltinBrowser,
        is_dev_direct: false,
        last_egress_ip: Some("203.0.113.88".to_string()),
        last_fingerprint_hash: Some("fp-unique-1".to_string()),
    }];
    let rw4 = evaluate_environment_preflight(EnvironmentPreflightInput {
        account: &acct_builtin,
        probe: &clean_probe,
        sibling_accounts: &sibling_builtin_fp,
        checked_at: now,
    });
    assert_eq!(rw4.status, EnvironmentPreflightStatus::Warn);
    let overlap_chk = rw4
        .checks
        .iter()
        .find(|c| c.id == "builtin_hardware_overlap")
        .unwrap();
    assert_eq!(overlap_chk.severity, PreflightSeverity::Warn);
    assert!(overlap_chk.message.contains("adspower"));
    assert!(overlap_chk.message.contains("bitbrowser"));
}

#[test]
fn phase15_adapter_pack_ed25519_verification_tamper_and_script_rejection() {
    use account_control_core::adapter_pack::{
        bundled_baseline_envelope, bundled_baseline_pack, sign_adapter_pack_with_key,
        AdapterPackVerifier,
    };
    use ed25519_dalek::SigningKey;

    let signing_key = SigningKey::from_bytes(&[7u8; 32]);
    let verifier = AdapterPackVerifier::default()
        .with_extra_public_key("test-ed25519-key", signing_key.verifying_key());

    // Bundled baseline must verify cleanly.
    verifier.verify_envelope(&bundled_baseline_envelope()).unwrap();

    // Valid signed update passes.
    let mut v2 = bundled_baseline_pack();
    v2.version = "1.1.0".to_string();
    let signed_v2 = sign_adapter_pack_with_key(&v2, &signing_key, "test-ed25519-key").unwrap();
    verifier.verify_envelope(&signed_v2).unwrap();

    // Tampered payload rejected.
    let mut tampered = signed_v2.clone();
    tampered.payload.endpoints.home_path = "/tampered".to_string();
    assert!(verifier.verify_envelope(&tampered).is_err());

    // Tampered signature rejected.
    let mut bad_sig = signed_v2.clone();
    bad_sig.signature_base64 = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA==".to_string();
    assert!(verifier.verify_envelope(&bad_sig).is_err());

    // Executable script pattern rejected even if validly signed!
    let mut js_pack = bundled_baseline_pack();
    js_pack.version = "1.2.0".to_string();
    js_pack
        .required_selectors
        .title_input
        .push("javascript:alert(1)".to_string());
    let signed_js = sign_adapter_pack_with_key(&js_pack, &signing_key, "test-ed25519-key").unwrap();
    assert!(verifier.verify_envelope(&signed_js).is_err());

    let mut fn_pack = bundled_baseline_pack();
    fn_pack.version = "1.2.1".to_string();
    fn_pack
        .optional_selectors
        .draft_item
        .push("() => document.cookie".to_string());
    let signed_fn = sign_adapter_pack_with_key(&fn_pack, &signing_key, "test-ed25519-key").unwrap();
    assert!(verifier.verify_envelope(&signed_fn).is_err());

    // Incompatible min_core_version rejected.
    let mut future_pack = bundled_baseline_pack();
    future_pack.version = "2.0.0".to_string();
    future_pack.min_core_version = "99.0.0".to_string();
    let signed_future =
        sign_adapter_pack_with_key(&future_pack, &signing_key, "test-ed25519-key").unwrap();
    assert!(verifier.verify_envelope(&signed_future).is_err());
}

#[tokio::test]
async fn phase15_shutdown_coordinator_drains_and_checkpoints_submitting_to_ambiguous() {
    use account_control_core::domain::{
        CreateBriefRequest, CreateChannelAccountRequest, CreatePersonaRequest, CreateProxyRequest,
        ExecutionBackend, PersonaStyleConfig, PlatformRendition, RenderedCardFile,
    };
    use account_control_core::shutdown::ShutdownCoordinator;
    use chrono::Utc;
    use std::time::Duration;
    use uuid::Uuid;

    let dir = TempDir::new().unwrap();
    let db_path = dir.path().join("shutdown.db");
    let vault = SecretVault::from_raw_bytes([0x55_u8; 32]);
    let store = Store::open(&db_path, vault).unwrap();
    let now = Utc::now();

    let persona = store
        .create_persona(
            CreatePersonaRequest {
                name: "ShutdownPersona".to_string(),
                topic_positioning: "test".to_string(),
                tone_of_voice: "calm".to_string(),
                default_template_id: TemplateId::Checklist,
                style_config: PersonaStyleConfig::default(),
            },
            now,
        )
        .unwrap();
    let proxy = store
        .create_proxy(
            CreateProxyRequest {
                label: "P".to_string(),
                scheme: ProxyScheme::Http,
                host: "127.0.0.1".to_string(),
                port: 18888,
                username: None,
                password: None,
            },
            now,
        )
        .unwrap();
    let acct = store
        .create_account(
            CreateChannelAccountRequest {
                persona_id: persona.id.clone(),
                platform: Platform::Xiaohongshu,
                display_name: "ShutdownAcct".to_string(),
                execution_backend: ExecutionBackend::BuiltinBrowser,
                external_profile_id: None,
                proxy_endpoint_id: Some(proxy.id.clone()),
                is_dev_direct: false,
            },
            now,
        )
        .unwrap();
    store
        .transition_account_status(&acct, ChannelAccountStatus::Active, None, now)
        .unwrap();

    let brief = store
        .create_brief(
            CreateBriefRequest {
                title: "Shutdown Brief".to_string(),
                topic_instruction: "Check shutdown".to_string(),
                reference_text: None,
                raw_image_paths: vec![],
                target_account_ids: vec![acct.id.clone()],
                require_canonical_review: false,
            },
            now,
        )
        .unwrap();
    let variant_id = Uuid::new_v4().to_string();
    store
        .upsert_variant(
            &variant_id,
            &brief.id,
            &acct.id,
            VariantStatus::Approved,
            "标题",
            "正文",
            &["标签".to_string()],
            TemplateId::Checklist,
            &[CardSpec {
                kind: CardKind::Cover,
                heading: "H".to_string(),
                bullets: vec![],
                body: "B".to_string(),
                footer: "F".to_string(),
                image_path: None,
            }],
            true,
            0,
            None,
            None,
            None,
            now,
        )
        .unwrap();
    let rend_id = Uuid::new_v4().to_string();
    store
        .save_rendition(&PlatformRendition {
            id: rend_id.clone(),
            variant_id: variant_id.clone(),
            version: 1,
            platform: Platform::Xiaohongshu,
            template_id: TemplateId::Checklist,
            ai_disclosure_enabled: true,
            image_urls: vec![],
            rendered_files: vec![RenderedCardFile {
                index: 0,
                path: dir.path().join("c1.png").to_string_lossy().to_string(),
                width: 1080,
                height: 1440,
                bytes: 128,
                sha256: "abc".to_string(),
                safe_zone_ok: true,
                overflow_detected: false,
            }],
            safe_zone_ok: true,
            overflow_detected: false,
            image_phashes: vec![0],
            output_dir: dir.path().to_string_lossy().to_string(),
            created_at: now,
        })
        .unwrap();
    let del = store
        .create_delivery(
            &acct.id,
            &variant_id,
            &rend_id,
            &build_idempotency_key(&acct.id, &rend_id, 1),
            now,
            now,
        )
        .unwrap();
    store
        .acquire_due_delivery_leases(now, "w1", 180, 2, 10)
        .unwrap();
    store
        .transition_delivery(
            &del.id,
            DraftDeliveryStatus::Uploading,
            None,
            false,
            false,
            None,
            None,
            false,
            now,
        )
        .unwrap();
    store
        .transition_delivery(
            &del.id,
            DraftDeliveryStatus::Submitting,
            None,
            true,
            false,
            None,
            None,
            false,
            now,
        )
        .unwrap();

    // Hold an in-flight guard that outlives the grace timeout so shutdown times out and checkpoints.
    let coord = ShutdownCoordinator::new();
    let _stuck_guard = coord.try_enter_in_flight().expect("enter in flight");
    let report = coord
        .begin_shutdown(&store, Duration::from_millis(50), now)
        .await
        .unwrap();
    assert!(!report.drained_cleanly);
    assert_eq!(report.remaining_in_flight, 1);
    assert_eq!(report.transitioned_deliveries, 1);
    assert!(report.wal_checkpointed);
    assert!(coord.try_enter_in_flight().is_none(), "no new tasks allowed after shutdown");

    let refreshed = store.get_delivery(&del.id).unwrap();
    assert_eq!(refreshed.status, DraftDeliveryStatus::Ambiguous);
    let events = store.list_audit_events().unwrap();
    assert!(events
        .iter()
        .any(|e| e.event_type == "delivery_shutdown_checkpointed" && e.entity_id == del.id));
}

#[test]
fn formal_transition_delivery_cas_and_lease_fencing_protect_terminal_delivered() {
    use account_control_core::domain::{
        CardKind, CardSpec, CreateBriefRequest, CreateChannelAccountRequest, CreatePersonaRequest,
        ExecutionBackend, PersonaStyleConfig, PlatformRendition, RenderedCardFile, VariantStatus,
    };
    use chrono::Utc;
    use uuid::Uuid;

    let dir = TempDir::new().unwrap();
    let db_path = dir.path().join("fencing.db");
    let vault = SecretVault::from_raw_bytes([0x55_u8; 32]);
    let store = Store::open(&db_path, vault).unwrap();
    let now = Utc::now();

    let persona = store
        .create_persona(
            CreatePersonaRequest {
                name: "形式化校验人设".to_string(),
                topic_positioning: "协议安全测试".to_string(),
                tone_of_voice: "精确".to_string(),
                default_template_id: TemplateId::Checklist,
                style_config: PersonaStyleConfig::default(),
            },
            now,
        )
        .unwrap();
    let acct = store
        .create_account(
            CreateChannelAccountRequest {
                persona_id: persona.id,
                platform: Platform::Xiaohongshu,
                display_name: "Fencing Test Acct".to_string(),
                execution_backend: ExecutionBackend::BuiltinBrowser,
                external_profile_id: None,
                proxy_endpoint_id: None,
                is_dev_direct: true,
            },
            now,
        )
        .unwrap();
    store
        .transition_account_status(&acct, ChannelAccountStatus::Active, None, now)
        .unwrap();

    let brief = store
        .create_brief(
            CreateBriefRequest {
                title: "Fencing Brief".to_string(),
                topic_instruction: "Verify lease fencing and CAS terminal protection".to_string(),
                reference_text: None,
                raw_image_paths: vec![],
                target_account_ids: vec![acct.id.clone()],
                require_canonical_review: false,
            },
            now,
        )
        .unwrap();
    let variant_id = Uuid::new_v4().to_string();
    store
        .upsert_variant(
            &variant_id,
            &brief.id,
            &acct.id,
            VariantStatus::Approved,
            "标题",
            "正文",
            &["标签".to_string()],
            TemplateId::Checklist,
            &[CardSpec {
                kind: CardKind::Cover,
                heading: "H".to_string(),
                bullets: vec![],
                body: "B".to_string(),
                footer: "F".to_string(),
                image_path: None,
            }],
            true,
            0,
            None,
            None,
            None,
            now,
        )
        .unwrap();
    let rend_id = Uuid::new_v4().to_string();
    store
        .save_rendition(&PlatformRendition {
            id: rend_id.clone(),
            variant_id: variant_id.clone(),
            version: 1,
            platform: Platform::Xiaohongshu,
            template_id: TemplateId::Checklist,
            ai_disclosure_enabled: true,
            image_urls: vec![],
            rendered_files: vec![RenderedCardFile {
                index: 0,
                path: dir.path().join("c1.png").to_string_lossy().to_string(),
                width: 1080,
                height: 1440,
                bytes: 128,
                sha256: "abc".to_string(),
                safe_zone_ok: true,
                overflow_detected: false,
            }],
            safe_zone_ok: true,
            overflow_detected: false,
            image_phashes: vec![0],
            output_dir: dir.path().to_string_lossy().to_string(),
            created_at: now,
        })
        .unwrap();

    let del = store
        .create_delivery(
            &acct.id,
            &variant_id,
            &rend_id,
            &build_idempotency_key(&acct.id, &rend_id, 1),
            now,
            now,
        )
        .unwrap();

    // First fenced lease produces a unique fencing token.
    let leased1 = store
        .acquire_due_delivery_leases_fenced(now, "worker-a", 240, 2, 10)
        .unwrap();
    assert_eq!(leased1.len(), 1);
    let token1 = leased1[0].lease_token.clone();
    assert!(token1.starts_with("worker-a:"));

    // Wrong fencing token must be rejected with Conflict.
    let wrong_token_err = store
        .transition_delivery_fenced(
            &del.id,
            DraftDeliveryStatus::Uploading,
            None,
            false,
            false,
            None,
            None,
            false,
            Some("worker-a:wrong-token"),
            now,
        )
        .unwrap_err();
    assert!(
        wrong_token_err.to_string().contains("stale lease fencing token"),
        "expected fencing conflict, got: {wrong_token_err}"
    );

    // Move Leased -> Uploading -> Submitting with valid token1, then recover via expiry.
    store
        .transition_delivery_fenced(
            &del.id,
            DraftDeliveryStatus::Uploading,
            None,
            false,
            false,
            None,
            None,
            false,
            Some(&token1),
            now,
        )
        .unwrap();
    store
        .transition_delivery_fenced(
            &del.id,
            DraftDeliveryStatus::Submitting,
            None,
            true,
            false,
            None,
            None,
            false,
            Some(&token1),
            now,
        )
        .unwrap();

    // Direct Submitting -> Scheduled must fail at state-machine boundary.
    assert!(store
        .transition_delivery_fenced(
            &del.id,
            DraftDeliveryStatus::Scheduled,
            None,
            false,
            false,
            None,
            None,
            true,
            Some(&token1),
            now,
        )
        .is_err());

    // Simulate lease expiry -> Ambiguous clears lease_owner; stale token1 can no longer write Delivered.
    let recovered = store
        .recover_interrupted_deliveries(now + chrono::Duration::seconds(300), false)
        .unwrap();
    assert_eq!(recovered.len(), 1);
    assert!(store
        .transition_delivery_fenced(
            &del.id,
            DraftDeliveryStatus::Delivered,
            Some("remote_stale".to_string()),
            false,
            false,
            None,
            None,
            true,
            Some(&token1),
            now,
        )
        .is_err());

    // Reconcile Ambiguous -> Scheduled, acquire second lease under same worker_id -> must get distinct token2.
    store
        .transition_delivery(
            &del.id,
            DraftDeliveryStatus::Scheduled,
            None,
            false,
            true,
            None,
            Some(now),
            true,
            now,
        )
        .unwrap();
    let leased2 = store
        .acquire_due_delivery_leases_fenced(now, "worker-a", 240, 2, 10)
        .unwrap();
    assert_eq!(leased2.len(), 1);
    let token2 = leased2[0].lease_token.clone();
    assert_ne!(token1, token2, "each lease acquisition must mint a fresh fencing token");

    // Complete delivery cleanly with token2 -> Delivered is strictly terminal.
    store
        .transition_delivery_fenced(
            &del.id,
            DraftDeliveryStatus::Uploading,
            None,
            false,
            false,
            None,
            None,
            false,
            Some(&token2),
            now,
        )
        .unwrap();
    store
        .transition_delivery_fenced(
            &del.id,
            DraftDeliveryStatus::Submitting,
            None,
            true,
            false,
            None,
            None,
            false,
            Some(&token2),
            now,
        )
        .unwrap();
    store
        .transition_delivery_fenced(
            &del.id,
            DraftDeliveryStatus::Delivered,
            Some("remote_final".to_string()),
            false,
            false,
            None,
            None,
            true,
            Some(&token2),
            now,
        )
        .unwrap();

    // Terminal Delivered cannot be overwritten to Scheduled, Ambiguous, or NeedsManualReconciliation.
    for forbidden in [
        DraftDeliveryStatus::Scheduled,
        DraftDeliveryStatus::Ambiguous,
        DraftDeliveryStatus::NeedsManualReconciliation,
    ] {
        assert!(
            store
                .transition_delivery(
                    &del.id,
                    forbidden,
                    None,
                    false,
                    false,
                    None,
                    None,
                    true,
                    now,
                )
                .is_err(),
            "Delivered must remain terminal against transition to {}",
            forbidden.as_str()
        );
    }
    assert_eq!(
        store.get_delivery(&del.id).unwrap().status,
        DraftDeliveryStatus::Delivered
    );
}
