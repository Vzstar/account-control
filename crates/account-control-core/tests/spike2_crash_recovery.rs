//! Spike 2 — Real OS-level Process Crash (`TerminateProcess` / `SIGKILL`) Recovery Proof.
//!
//! Spawns the real `spike2-crash-worker` child process against a shared SQLite WAL
//! database, waits until the child durably transitions a `DraftDelivery` into
//! `submitting`, kills the child ungracefully mid-flight, then opens a fresh
//! `Store` + `Orchestrator` and verifies:
//!   1. Zero SQLite WAL corruption and zero lost jobs.
//!   2. 100% of interrupted `submitting` jobs transition to `ambiguous` on restart.
//!   3. Mandatory `DeliveryReconciliation` achieves 0 duplicate drafts across both
//!      `found` (remote draft already saved) and `absent` (safe retry) outcomes.
//!   4. Records exact measured startup-recovery + reconciliation latencies over 10 trials.

use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use account_control_core::ai_router::{AiRoleEndpoint, AiRouter, AiRouterConfig};
use account_control_core::clock::ManualClock;
use account_control_core::data_dir::DataDirLock;
use account_control_core::domain::{
    build_idempotency_key, BrowserOperation, BrowserRunnerRequest, BrowserRunnerResponse, CardKind,
    CardRenderRequest, CardRenderResponse, CardSpec, ChannelAccountStatus, CreateBriefRequest,
    CreateChannelAccountRequest, CreatePersonaRequest, CreateProxyRequest, DraftDeliveryStatus,
    EnvironmentPreflightProbeOutput, ExecutionBackend, PersonaStyleConfig, Platform,
    PlatformRendition, ProxyScheme, ReconcileStatus, RenderedCardFile, TemplateId, VariantStatus,
};
use account_control_core::error::CoreError;
use account_control_core::orchestrator::{Orchestrator, OrchestratorConfig};
use account_control_core::runners::{BrowserRunner, CardRenderer};
use account_control_core::store::Store;
use account_control_core::vault::{SecretVault, MASTER_KEY_ENV};
use async_trait::async_trait;
use chrono::{Duration, TimeZone, Utc};
use serde_json::json;
use tempfile::TempDir;
use uuid::Uuid;

struct Spike2BrowserDouble {
    remote_draft_already_saved: bool,
    upload_calls: Arc<Mutex<usize>>,
    reconcile_calls: Arc<Mutex<usize>>,
}

#[async_trait]
impl BrowserRunner for Spike2BrowserDouble {
    async fn execute(&self, req: BrowserRunnerRequest) -> Result<BrowserRunnerResponse, CoreError> {
        match req.operation {
            BrowserOperation::ReconcileDraft => {
                *self.reconcile_calls.lock().unwrap() += 1;
                if self.remote_draft_already_saved {
                    Ok(BrowserRunnerResponse {
                        ok: true,
                        updated_storage_state: None,
                        remote_draft_id: Some("xhs_crash_recovered_draft".to_string()),
                        reconcile_status: Some(ReconcileStatus::Found),
                        canary_checks: None,
                        preflight_probe: None,
                        error: None,
                    })
                } else {
                    Ok(BrowserRunnerResponse {
                        ok: true,
                        updated_storage_state: None,
                        remote_draft_id: None,
                        reconcile_status: Some(ReconcileStatus::Absent),
                        canary_checks: None,
                        preflight_probe: None,
                        error: None,
                    })
                }
            }
            BrowserOperation::UploadAndSaveDraft => {
                *self.upload_calls.lock().unwrap() += 1;
                Ok(BrowserRunnerResponse {
                    ok: true,
                    updated_storage_state: None,
                    remote_draft_id: Some("xhs_retried_after_absent".to_string()),
                    reconcile_status: None,
                    canary_checks: None,
                    preflight_probe: None,
                    error: None,
                })
            }
            BrowserOperation::EnvironmentPreflight => Ok(BrowserRunnerResponse {
                ok: true,
                updated_storage_state: None,
                remote_draft_id: None,
                reconcile_status: None,
                canary_checks: None,
                preflight_probe: Some(EnvironmentPreflightProbeOutput {
                    proxy_reachable: true,
                    proxy_latency_ms: Some(120),
                    observed_egress_ip: Some("198.51.100.10".to_string()),
                    observed_geo_country: Some("CN".to_string()),
                    observed_geo_timezone: Some("Asia/Shanghai".to_string()),
                    datacenter_ip: Some(false),
                    webrtc_ips: vec!["198.51.100.10".to_string()],
                    webdriver_detected: false,
                    browser_timezone: Some("Asia/Shanghai".to_string()),
                    browser_locale: Some("zh-CN".to_string()),
                    fingerprint_hash: Some(format!("fp-{}", req.account_id)),
                    proxy_error: None,
                }),
                error: None,
            }),
            _ => Ok(BrowserRunnerResponse {
                ok: true,
                updated_storage_state: None,
                remote_draft_id: None,
                reconcile_status: None,
                canary_checks: None,
                preflight_probe: None,
                error: None,
            }),
        }
    }
}

struct NoopRenderer;

#[async_trait]
impl CardRenderer for NoopRenderer {
    async fn render(&self, _req: CardRenderRequest) -> Result<CardRenderResponse, CoreError> {
        Ok(CardRenderResponse {
            ok: true,
            render_duration_ms: 1,
            rendered_files: vec![],
            error: None,
        })
    }
}

#[tokio::test]
async fn spike2_os_process_kill_recovery_benchmark() {
    let worker_bin = env!("CARGO_BIN_EXE_spike2-crash-worker");
    let key_hex = "1111111111111111111111111111111111111111111111111111111111111111";
    let vault = SecretVault::from_key_str(key_hex).unwrap();

    let total_trials = 10_usize;
    let mut recover_latencies_ms = Vec::with_capacity(total_trials);
    let mut duplicate_drafts = 0_usize;

    for trial in 0..total_trials {
        let tempdir = TempDir::new().unwrap();
        let db_path = tempdir.path().join("account_control.db");
        let store = Store::open(&db_path, vault.clone()).unwrap();

        let base_now = Utc.with_ymd_and_hms(2026, 5, 10, 10, 0, 0).unwrap();
        let persona = store
            .create_persona(
                CreatePersonaRequest {
                    name: "Spike2 Persona".to_string(),
                    topic_positioning: "Crash recovery test".to_string(),
                    tone_of_voice: "Neutral".to_string(),
                    default_template_id: TemplateId::Checklist,
                    style_config: PersonaStyleConfig::default(),
                },
                base_now,
            )
            .unwrap();
        let proxy = store
            .create_proxy(
                CreateProxyRequest {
                    label: "Spike2 Proxy".to_string(),
                    scheme: ProxyScheme::Http,
                    host: "127.0.0.1".to_string(),
                    port: 19000 + trial as u16,
                    username: Some("u".to_string()),
                    password: Some("p".to_string()),
                },
                base_now,
            )
            .unwrap();
        let account = store
            .create_account(
                CreateChannelAccountRequest {
                    persona_id: persona.id.clone(),
                    platform: Platform::Xiaohongshu,
                    display_name: format!("Spike2-Account-{trial}"),
                    execution_backend: ExecutionBackend::BuiltinBrowser,
                    external_profile_id: None,
                    proxy_endpoint_id: Some(proxy.id.clone()),
                    is_dev_direct: false,
                },
                base_now,
            )
            .unwrap();
        store
            .save_account_storage_state(&account, &json!({"cookies": []}), base_now)
            .unwrap();
        store
            .transition_account_status(&account, ChannelAccountStatus::Active, None, base_now)
            .unwrap();
        store
            .record_canary_result(&account, true, "fresh", base_now)
            .unwrap();

        let brief = store
            .create_brief(
                CreateBriefRequest {
                    title: "Crash Proof Brief".to_string(),
                    topic_instruction: "Verify WAL crash recovery".to_string(),
                    reference_text: None,
                    raw_image_paths: vec![],
                    target_account_ids: vec![account.id.clone()],
                    require_canonical_review: false,
                },
                base_now,
            )
            .unwrap();

        let variant_id = Uuid::new_v4().to_string();
        let cards = vec![CardSpec {
            kind: CardKind::Cover,
            heading: "Crash Recovery".to_string(),
            bullets: vec![],
            body: "SQLite WAL".to_string(),
            footer: "Spike2".to_string(),
            image_path: None,
        }];
        store
            .upsert_variant(
                &variant_id,
                &brief.id,
                &account.id,
                VariantStatus::Approved,
                "崩溃恢复测试",
                "验证 SQLite WAL 在强制杀进程后的零重复恢复",
                &["系统架构".to_string()],
                TemplateId::Checklist,
                &cards,
                true,
                0,
                None,
                None,
                None,
                base_now,
            )
            .unwrap();

        let rendition_id = Uuid::new_v4().to_string();
        let rendition = PlatformRendition {
            id: rendition_id.clone(),
            variant_id: variant_id.clone(),
            version: 1,
            platform: Platform::Xiaohongshu,
            template_id: TemplateId::Checklist,
            ai_disclosure_enabled: true,
            image_urls: vec![],
            rendered_files: vec![RenderedCardFile {
                index: 0,
                path: tempdir
                    .path()
                    .join("card-01.png")
                    .to_string_lossy()
                    .to_string(),
                width: 1080,
                height: 1440,
                bytes: 1024,
                sha256: "deadbeef".to_string(),
                safe_zone_ok: true,
                overflow_detected: false,
            }],
            safe_zone_ok: true,
            overflow_detected: false,
            image_phashes: vec![0],
            output_dir: tempdir.path().to_string_lossy().to_string(),
            created_at: base_now,
        };
        store.save_rendition(&rendition).unwrap();

        let idem_key = build_idempotency_key(&account.id, &rendition_id, 1);
        let delivery = store
            .create_delivery(
                &account.id,
                &variant_id,
                &rendition_id,
                &idem_key,
                base_now - Duration::seconds(5),
                base_now,
            )
            .unwrap();
        drop(store);

        // Spawn real OS child process that leases & advances to `submitting` then hangs.
        let mut child = Command::new(worker_bin)
            .arg(&db_path)
            .env(MASTER_KEY_ENV, key_hex)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn spike2-crash-worker");

        let mut reader = BufReader::new(child.stdout.take().unwrap());
        let mut line = String::new();
        reader.read_line(&mut line).expect("read worker signal");
        assert!(
            line.trim() == format!("SUBMITTING:{}", delivery.id),
            "unexpected child output: {line}"
        );

        let duplicate = Command::new(env!("CARGO_BIN_EXE_account-control-server"))
            .current_dir(tempdir.path())
            .env(MASTER_KEY_ENV, key_hex)
            .env("ACCOUNT_CONTROL_DATA_DIR", tempdir.path())
            .env("ACCOUNT_CONTROL_BIND", "invalid")
            .output();

        // Ungraceful abrupt kill (TerminateProcess on Windows / SIGKILL on Unix).
        child.kill().expect("kill child worker mid-submitting");
        let _ = child.wait();
        let duplicate = duplicate.expect("run duplicate server");
        assert_eq!(duplicate.status.code(), Some(1));
        assert!(
            String::from_utf8_lossy(&duplicate.stderr).contains("data directory is already in use")
        );

        // Now measure cold reopen + startup_recover + DeliveryReconciliation.
        let t0 = Instant::now();
        let recovered_store = Store::open(&db_path, vault.clone())
            .unwrap()
            .with_data_dir_lock(DataDirLock::acquire(tempdir.path()).expect("reclaim after crash"));
        assert_eq!(
            recovered_store.get_delivery(&delivery.id).unwrap().status,
            DraftDeliveryStatus::Submitting,
            "WAL must preserve durable submitting state across hard kill"
        );

        let remote_already_saved = trial % 2 == 0;
        let upload_calls = Arc::new(Mutex::new(0_usize));
        let reconcile_calls = Arc::new(Mutex::new(0_usize));
        let browser = Arc::new(Spike2BrowserDouble {
            remote_draft_already_saved: remote_already_saved,
            upload_calls: upload_calls.clone(),
            reconcile_calls: reconcile_calls.clone(),
        });
        let clock = Arc::new(ManualClock::new(base_now + Duration::seconds(10)));
        let ai_router = AiRouter::new(AiRouterConfig {
            canonical_writer: AiRoleEndpoint {
                base_url: "http://127.0.0.1:1/v1".to_string(),
                api_key: String::new(),
                model: "unused".to_string(),
                temperature: 0.0,
            },
            variant_adapter: AiRoleEndpoint {
                base_url: "http://127.0.0.1:1/v1".to_string(),
                api_key: String::new(),
                model: "unused".to_string(),
                temperature: 0.0,
            },
            embedding: AiRoleEndpoint {
                base_url: "http://127.0.0.1:1/v1".to_string(),
                api_key: String::new(),
                model: "unused".to_string(),
                temperature: 0.0,
            },
            optional_image_gen: None,
            request_timeout: std::time::Duration::from_secs(5),
        })
        .unwrap();

        let orch = Orchestrator::new(
            recovered_store.clone(),
            ai_router,
            browser,
            Arc::new(NoopRenderer),
            clock.clone(),
            OrchestratorConfig {
                media_root_dir: tempdir.path().join("media"),
                browser_engine: "camoufox".to_string(),
                browser_transport: "dom".to_string(),
                creator_base_url: "https://creator.xiaohongshu.com".to_string(),
                max_concurrent_browsers: 2,
                per_account_hourly_cap: 10,
                jitter_min_secs: 5,
                jitter_max_secs: 5,
                lease_duration_secs: 180,
                max_reconcile_attempts: 3,
                dedup_thresholds: Default::default(),
                alert_webhook_url: None,
                worker_id: "spike2-recovery-node".to_string(),
                preflight_validity_hours: 24,
                enforce_preflight_before_exec: true,
            },
        );

        let recovered_n = orch.startup_recover().unwrap();
        assert_eq!(recovered_n, 1);
        assert_eq!(
            recovered_store.get_delivery(&delivery.id).unwrap().status,
            DraftDeliveryStatus::Ambiguous
        );

        let tick1 = orch.scheduler_tick().await.unwrap();
        assert_eq!(tick1.reconciled_count, 1);
        let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
        recover_latencies_ms.push(elapsed_ms);

        assert_eq!(*reconcile_calls.lock().unwrap(), 1);
        if remote_already_saved {
            assert_eq!(
                recovered_store.get_delivery(&delivery.id).unwrap().status,
                DraftDeliveryStatus::Delivered
            );
            let uploads = *upload_calls.lock().unwrap();
            if uploads > 0 {
                duplicate_drafts += uploads;
            }
            assert_eq!(
                uploads, 0,
                "found remote draft must yield 0 duplicate uploads"
            );
        } else {
            assert_eq!(
                recovered_store.get_delivery(&delivery.id).unwrap().status,
                DraftDeliveryStatus::Scheduled
            );
            clock.advance(Duration::minutes(5));
            let tick2 = orch.scheduler_tick().await.unwrap();
            assert_eq!(tick2.deliveries_processed, 1);
            assert_eq!(*upload_calls.lock().unwrap(), 1);
            assert_eq!(
                recovered_store.get_delivery(&delivery.id).unwrap().status,
                DraftDeliveryStatus::Delivered
            );
        }
    }

    recover_latencies_ms.sort_by(|a, b| a.total_cmp(b));
    let min = recover_latencies_ms[0];
    let median = (recover_latencies_ms[4] + recover_latencies_ms[5]) / 2.0;
    let p95 = recover_latencies_ms[9];
    println!(
        "SPIKE2_METRICS: trials={} duplicate_drafts={} min_ms={:.2} median_ms={:.2} max_p95_ms={:.2}",
        total_trials, duplicate_drafts, min, median, p95
    );
    assert_eq!(duplicate_drafts, 0);
}
