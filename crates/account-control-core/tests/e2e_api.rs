use std::collections::VecDeque;
use std::path::Path;
use std::sync::{Arc, Mutex};

use account_control_core::ai_router::{AiRoleEndpoint, AiRouter, AiRouterConfig};
use account_control_core::api::build_router;
use account_control_core::clock::{Clock, ManualClock};
use account_control_core::domain::{
    AccountVariant, AuditEvent, Brief, BriefDetailResponse, BriefStatus, BrowserOperation,
    BrowserRunnerError, BrowserRunnerRequest, BrowserRunnerResponse, CanaryChecks,
    CanaryProbeResult, CardRenderRequest, CardRenderResponse, ChannelAccount, ChannelAccountStatus,
    DraftDelivery, DraftDeliveryStatus, Persona, ProxyEndpoint, ReconcileStatus, RenderedCardFile,
    RunnerErrorCode, SchedulerTickReport, TemplateId,
};
use account_control_core::error::CoreError;
use account_control_core::gates::local_char_ngram_embedding;
use account_control_core::orchestrator::{Orchestrator, OrchestratorConfig};
use account_control_core::runners::{BrowserRunner, CardRenderer};
use account_control_core::store::Store;
use account_control_core::vault::SecretVault;
use async_trait::async_trait;
use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use axum::routing::post;
use axum::{Json, Router};
use chrono::{Duration, TimeZone, Utc};
use http_body_util::BodyExt;
use image::{Rgb, RgbImage};
use rusqlite::Connection;
use serde::de::DeserializeOwned;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tempfile::TempDir;
use tower::ServiceExt;

// --- Outer Seam 1: Local HTTP OpenAI-Compatible Mock + Webhook Receiver ---

#[derive(Default)]
struct MockAiState {
    canonical_responses: VecDeque<String>,
    variant_responses: VecDeque<String>,
    webhook_events: Vec<Value>,
}

async fn start_mock_http_server(state: Arc<Mutex<MockAiState>>) -> String {
    let app = Router::new()
        .route(
            "/v1/chat/completions",
            post({
                let state = state.clone();
                move |Json(body): Json<Value>| {
                    let state = state.clone();
                    async move {
                        let prompt_str = body["messages"]
                            .as_array()
                            .map(|arr| {
                                arr.iter()
                                    .filter_map(|m| m["content"].as_str())
                                    .collect::<Vec<_>>()
                                    .join("\n")
                            })
                            .unwrap_or_default();

                        let mut guard = state.lock().unwrap();
                        let content = if prompt_str.contains("CanonicalAsset schema") {
                            guard.canonical_responses.pop_front().unwrap_or_else(|| {
                                json!({
                                    "core_angle": "用结构化三步法建立高效晨间习惯，告别拖延焦虑",
                                    "headline": "三步打造高效晨间工作流",
                                    "key_points": [
                                        "固定起床后前30分钟不看短视频",
                                        "用清单法锁定当天唯一核心目标",
                                        "结合番茄钟完成首个深度工作块",
                                        "午间复盘避免下午精力断崖"
                                    ],
                                    "body_outline": "拆解晨间失控根因，给出可执行三步清单与避坑建议。",
                                    "suggested_hashtags": ["效率提升", "晨间习惯", "自律打卡", "工作流"],
                                    "target_card_count": 4
                                })
                                .to_string()
                            })
                        } else {
                            guard.variant_responses.pop_front().unwrap_or_else(|| {
                                let is_second = prompt_str.contains("Account B")
                                    || prompt_str.contains("极简实操");
                                if is_second {
                                    json!({
                                        "title": "打工人早起防摆烂清单",
                                        "body": "每天早上刷手机半小时？换个打工人视角，用极简三步把早起前1小时稳稳收回来，亲测一周状态拉满。",
                                        "hashtags": ["职场自律", "极简清单", "效率神器"],
                                        "template_id": "breakdown",
                                        "cards": [
                                            {"kind": "cover", "heading": "早起防摆烂实操", "bullets": [], "body": "打工人亲测有效", "footer": "实操派"},
                                            {"kind": "body", "heading": "物理隔离手机", "bullets": ["充电线放到客厅", "闹钟用独立实体表"], "body": "消除睁眼刷信息的摩擦成本", "footer": "01"},
                                            {"kind": "body", "heading": "只写一件必做事项", "bullets": ["拒绝十项待办清单", "优先攻克最难任务"], "body": "减少决策疲劳才能立即启动", "footer": "02"},
                                            {"kind": "body", "heading": "25分钟快速进入心流", "bullets": ["倒一杯温水立刻开工", "完成后给自己小奖励"], "body": "先完成再完美", "footer": "03"}
                                        ]
                                    })
                                    .to_string()
                                } else {
                                    json!({
                                        "title": "晨间深度专注成长指南",
                                        "body": "复盘了半年低效早晨后发现，决定全天产出的不是早起时间，而是醒来后的认知顺序。这份结构化复盘分享给想提升专注力的你。",
                                        "hashtags": ["个人成长", "深度工作", "时间管理"],
                                        "template_id": "checklist",
                                        "cards": [
                                            {"kind": "cover", "heading": "认知顺序决定专注力", "bullets": [], "body": "结构化晨间复盘", "footer": "成长笔记"},
                                            {"kind": "body", "heading": "保护清醒后的黄金窗口", "bullets": ["延迟打开社交软件", "保持低刺激信息输入"], "body": "大脑前额叶在晨间最清晰", "footer": "Step 1"},
                                            {"kind": "body", "heading": "锚定单一高杠杆目标", "bullets": ["识别真正推动进度的事", "屏蔽琐碎杂务干扰"], "body": "少做不重要的事就是提速", "footer": "Step 2"},
                                            {"kind": "body", "heading": "建立可视化复盘闭环", "bullets": ["记录专注时长与卡点", "每周微调作息节奏"], "body": "持续迭代个人系统", "footer": "Step 3"}
                                        ]
                                    })
                                    .to_string()
                                }
                            })
                        };

                        Json(json!({
                            "id": "chatcmpl-mock",
                            "object": "chat.completion",
                            "choices": [{
                                "index": 0,
                                "message": { "role": "assistant", "content": content },
                                "finish_reason": "stop"
                            }]
                        }))
                    }
                }
            }),
        )
        .route(
            "/v1/embeddings",
            post(|Json(body): Json<Value>| async move {
                let input = body["input"].as_str().unwrap_or_default();
                let vec = local_char_ngram_embedding(input, 4096);
                Json(json!({
                    "object": "list",
                    "data": [{ "object": "embedding", "index": 0, "embedding": vec }]
                }))
            }),
        )
        .route(
            "/webhook",
            post({
                let state = state.clone();
                move |Json(body): Json<Value>| {
                    let state = state.clone();
                    async move {
                        state.lock().unwrap().webhook_events.push(body);
                        StatusCode::OK
                    }
                }
            }),
        );

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    format!("http://{addr}")
}

// --- Outer Seam 2: Deterministic CardRenderer & BrowserRunner Doubles ---

/// Generates real 1080x1440 PNG files whose visual patterns depend deterministically
/// on template_id, persona colors, and card content so real pHash works authentically.
struct DeterministicCardRenderer {
    force_identical_pattern: Arc<Mutex<bool>>,
}

impl DeterministicCardRenderer {
    fn new() -> Self {
        Self {
            force_identical_pattern: Arc::new(Mutex::new(false)),
        }
    }
}

fn write_deterministic_card_png(
    path: &Path,
    seed_str: &str,
    template: TemplateId,
    card_idx: usize,
) -> (u64, String) {
    let mut img = RgbImage::new(1080, 1440);
    let mut hash: u64 = 14695981039346656037;
    for b in seed_str.as_bytes() {
        hash ^= *b as u64;
        hash = hash.wrapping_mul(1099511628211);
    }
    let bg_r = (210 + (hash % 40)) as u8;
    let bg_g = (210 + ((hash >> 8) % 40)) as u8;
    let bg_b = (210 + ((hash >> 16) % 40)) as u8;

    for pixel in img.pixels_mut() {
        *pixel = Rgb([bg_r, bg_g, bg_b]);
    }

    // Draw distinctive high-contrast geometric bands inside the 3:4 safe zone
    // based on template and content hash so distinct variants produce large pHash
    // Hamming distance while identical content produces Hamming distance 0.
    let accent = Rgb([
        (30 + ((hash >> 24) % 150)) as u8,
        (30 + ((hash >> 32) % 150)) as u8,
        (30 + ((hash >> 40) % 150)) as u8,
    ]);
    let bar_count = 3 + ((hash >> 4) % 5) as u32;
    for b in 0..bar_count {
        let shift = (((hash >> ((b * 7) % 48)) & 0xFF) as u32) * 2;
        match template {
            TemplateId::Checklist => {
                let y0 = 160 + b * 170 + (card_idx as u32 * 13);
                let x0 = 90 + (shift % 220);
                let x1 = (x0 + 360 + (shift % 320)).min(940);
                for y in y0..(y0 + 70).min(1200) {
                    for x in x0..x1 {
                        img.put_pixel(x, y, accent);
                    }
                }
            }
            TemplateId::Breakdown => {
                let x0 = 90 + (b % 2) * 430;
                let y0 = 180 + (b / 2) * 320 + (shift % 80);
                for y in y0..(y0 + 210).min(1200) {
                    for x in x0..(x0 + 370).min(940) {
                        img.put_pixel(x, y, accent);
                    }
                }
            }
            TemplateId::Headline => {
                let y0 = 240 + b * 180;
                let w = 240 + ((shift * 3) % 600);
                let x0 = 100 + ((940 - 100 - w) / 2);
                for y in y0..(y0 + 110).min(1200) {
                    for x in x0..(x0 + w).min(940) {
                        img.put_pixel(x, y, accent);
                    }
                }
            }
        }
    }

    img.save(path).expect("save deterministic png");
    let bytes = std::fs::read(path).expect("read saved png");
    let sha = hex::encode(Sha256::digest(&bytes));
    (bytes.len() as u64, sha)
}

#[async_trait]
impl CardRenderer for DeterministicCardRenderer {
    async fn render(&self, req: CardRenderRequest) -> Result<CardRenderResponse, CoreError> {
        std::fs::create_dir_all(&req.output_dir)?;
        let identical = *self.force_identical_pattern.lock().unwrap();
        let mut files = Vec::with_capacity(req.cards.len());
        for (idx, card) in req.cards.iter().enumerate() {
            let fname = format!("card-{:02}.png", idx + 1);
            let full_path = Path::new(&req.output_dir).join(&fname);
            let seed = if identical {
                format!("STATIC-IDENTICAL-CARD-{idx}")
            } else {
                format!(
                    "{:?}|{}|{}|{}|{}",
                    req.template_id,
                    req.persona_style.accent_color,
                    card.heading,
                    card.body,
                    card.bullets.join(",")
                )
            };
            let tpl = if identical {
                TemplateId::Checklist
            } else {
                req.template_id
            };
            let (bytes, sha256) = write_deterministic_card_png(&full_path, &seed, tpl, idx);
            files.push(RenderedCardFile {
                index: idx,
                path: full_path.to_string_lossy().to_string(),
                width: 1080,
                height: 1440,
                bytes,
                sha256,
                safe_zone_ok: true,
                overflow_detected: false,
            });
        }

        Ok(CardRenderResponse {
            ok: true,
            render_duration_ms: 12,
            rendered_files: files,
            error: None,
        })
    }
}

type BrowserHandler = Box<dyn Fn(&BrowserRunnerRequest) -> BrowserRunnerResponse + Send + Sync>;

struct ScriptedBrowserRunner {
    calls: Arc<Mutex<Vec<BrowserRunnerRequest>>>,
    handler: Arc<Mutex<BrowserHandler>>,
}

impl ScriptedBrowserRunner {
    fn new() -> Self {
        Self {
            calls: Arc::new(Mutex::new(Vec::new())),
            handler: Arc::new(Mutex::new(Box::new(default_browser_response))),
        }
    }

    fn set_handler<F>(&self, f: F)
    where
        F: Fn(&BrowserRunnerRequest) -> BrowserRunnerResponse + Send + Sync + 'static,
    {
        *self.handler.lock().unwrap() = Box::new(f);
    }

    fn calls(&self) -> Vec<BrowserRunnerRequest> {
        self.calls.lock().unwrap().clone()
    }
}

fn default_browser_response(req: &BrowserRunnerRequest) -> BrowserRunnerResponse {
    match req.operation {
        BrowserOperation::OpenInteractiveSession => BrowserRunnerResponse {
            ok: true,
            updated_storage_state: Some(json!({
                "cookies": [{ "name": "xhs_session_secret", "value": format!("secret-cookie-{}", req.account_id) }]
            })),
            remote_draft_id: None,
            reconcile_status: None,
            canary_checks: None,
            error: None,
        },
        BrowserOperation::VerifySession => BrowserRunnerResponse {
            ok: true,
            updated_storage_state: None,
            remote_draft_id: None,
            reconcile_status: None,
            canary_checks: Some(CanaryChecks {
                session_valid: true,
                dom_selectors_ok: true,
                api_reachable: true,
                details: "creator dashboard healthy".to_string(),
            }),
            error: None,
        },
        BrowserOperation::UploadAndSaveDraft => {
            let key = req
                .payload
                .as_ref()
                .map(|p| p.idempotency_key.clone())
                .unwrap_or_default();
            BrowserRunnerResponse {
                ok: true,
                updated_storage_state: Some(json!({
                    "cookies": [{ "name": "xhs_session_secret", "value": format!("refreshed-{}", req.account_id) }]
                })),
                remote_draft_id: Some(format!("xhs_draft_{}", &key[..key.len().min(20)])),
                reconcile_status: None,
                canary_checks: None,
                error: None,
            }
        }
        BrowserOperation::ReconcileDraft => BrowserRunnerResponse {
            ok: true,
            updated_storage_state: None,
            remote_draft_id: None,
            reconcile_status: Some(ReconcileStatus::Absent),
            canary_checks: None,
            error: None,
        },
    }
}

#[async_trait]
impl BrowserRunner for ScriptedBrowserRunner {
    async fn execute(&self, req: BrowserRunnerRequest) -> Result<BrowserRunnerResponse, CoreError> {
        self.calls.lock().unwrap().push(req.clone());
        let handler = self.handler.lock().unwrap();
        Ok(handler(&req))
    }
}

// --- Test Harness ---

struct TestHarness {
    _tempdir: TempDir,
    db_path: std::path::PathBuf,
    router: Router,
    clock: Arc<ManualClock>,
    ai_state: Arc<Mutex<MockAiState>>,
    browser: Arc<ScriptedBrowserRunner>,
    renderer: Arc<DeterministicCardRenderer>,
}

impl TestHarness {
    async fn new() -> Self {
        let tempdir = TempDir::new().unwrap();
        let db_path = tempdir.path().join("account_control.db");
        let media_dir = tempdir.path().join("media");

        let ai_state = Arc::new(Mutex::new(MockAiState::default()));
        let mock_base = start_mock_http_server(ai_state.clone()).await;

        let vault = SecretVault::from_raw_bytes([0x42_u8; 32]);
        let store = Store::open(&db_path, vault).unwrap();

        let ai_cfg = AiRouterConfig {
            canonical_writer: AiRoleEndpoint {
                base_url: format!("{mock_base}/v1"),
                api_key: "test-key".to_string(),
                model: "mock-canonical".to_string(),
                temperature: 0.2,
            },
            variant_adapter: AiRoleEndpoint {
                base_url: format!("{mock_base}/v1"),
                api_key: "test-key".to_string(),
                model: "mock-variant".to_string(),
                temperature: 0.5,
            },
            embedding: AiRoleEndpoint {
                base_url: format!("{mock_base}/v1"),
                api_key: "test-key".to_string(),
                model: "mock-embed".to_string(),
                temperature: 0.0,
            },
            optional_image_gen: None,
            request_timeout: std::time::Duration::from_secs(10),
        };
        let ai_router = AiRouter::new(ai_cfg).unwrap();
        let browser = Arc::new(ScriptedBrowserRunner::new());
        let renderer = Arc::new(DeterministicCardRenderer::new());
        let clock = Arc::new(ManualClock::new(
            Utc.with_ymd_and_hms(2026, 5, 1, 9, 0, 0).unwrap(),
        ));

        let orch_cfg = OrchestratorConfig {
            media_root_dir: media_dir,
            browser_engine: "camoufox".to_string(),
            browser_transport: "dom".to_string(),
            creator_base_url: "https://creator.xiaohongshu.com".to_string(),
            max_concurrent_browsers: 2,
            per_account_hourly_cap: 10,
            jitter_min_secs: 30,
            jitter_max_secs: 60,
            lease_duration_secs: 180,
            max_reconcile_attempts: 3,
            dedup_thresholds: Default::default(),
            alert_webhook_url: Some(format!("{mock_base}/webhook")),
            worker_id: "test-worker".to_string(),
        };

        let orch = Orchestrator::new(
            store,
            ai_router,
            browser.clone(),
            renderer.clone(),
            clock.clone(),
            orch_cfg,
        );
        let router = build_router(orch);

        Self {
            _tempdir: tempdir,
            db_path,
            router,
            clock,
            ai_state,
            browser,
            renderer,
        }
    }

    async fn request(&self, method: Method, uri: &str, body: Option<Value>) -> (StatusCode, Vec<u8>) {
        let builder = Request::builder().method(method).uri(uri);
        let req = match body {
            Some(v) => builder
                .header("content-type", "application/json")
                .body(Body::from(serde_json::to_vec(&v).unwrap()))
                .unwrap(),
            None => builder.body(Body::empty()).unwrap(),
        };
        let resp = self.router.clone().oneshot(req).await.unwrap();
        let status = resp.status();
        let bytes = resp.into_body().collect().await.unwrap().to_bytes().to_vec();
        (status, bytes)
    }

    async fn json_req<T: DeserializeOwned>(
        &self,
        method: Method,
        uri: &str,
        body: Option<Value>,
        expected_status: StatusCode,
    ) -> T {
        let (status, bytes) = self.request(method, uri, body).await;
        assert_eq!(
            status,
            expected_status,
            "unexpected status for {uri}: body={}",
            String::from_utf8_lossy(&bytes)
        );
        serde_json::from_slice(&bytes).expect("parse response json")
    }

    async fn setup_account(
        &self,
        persona_name: &str,
        template: &str,
        accent: &str,
        proxy_port: u16,
        account_name: &str,
    ) -> (Persona, ProxyEndpoint, ChannelAccount) {
        let persona: Persona = self
            .json_req(
                Method::POST,
                "/api/v1/personas",
                Some(json!({
                    "name": persona_name,
                    "topic_positioning": format!("{persona_name} 深度内容"),
                    "tone_of_voice": "克制干货",
                    "default_template_id": template,
                    "style_config": {
                        "primary_color": "#1F2937",
                        "accent_color": accent,
                        "background_color": "#FFFDF9",
                        "badge_text": persona_name
                    }
                })),
                StatusCode::CREATED,
            )
            .await;

        let proxy: ProxyEndpoint = self
            .json_req(
                Method::POST,
                "/api/v1/proxies",
                Some(json!({
                    "label": format!("Proxy-{proxy_port}"),
                    "scheme": "http",
                    "host": "10.0.0.1",
                    "port": proxy_port,
                    "username": format!("user_{proxy_port}"),
                    "password": format!("super_secret_pw_{proxy_port}")
                })),
                StatusCode::CREATED,
            )
            .await;

        let account: ChannelAccount = self
            .json_req(
                Method::POST,
                "/api/v1/accounts",
                Some(json!({
                    "persona_id": persona.id,
                    "platform": "xiaohongshu",
                    "display_name": account_name,
                    "proxy_endpoint_id": proxy.id,
                    "is_dev_direct": false
                })),
                StatusCode::CREATED,
            )
            .await;

        let active: ChannelAccount = self
            .json_req(
                Method::POST,
                &format!("/api/v1/accounts/{}/session/login", account.id),
                Some(json!({})),
                StatusCode::OK,
            )
            .await;
        assert_eq!(active.status, ChannelAccountStatus::Active);

        (persona, proxy, active)
    }
}

// =========================================================================
// Test A: Master Key Fail-Fast & AEAD Ciphertext-at-Rest (ADR-0005)
// =========================================================================

#[tokio::test]
async fn test_vault_fail_fast_and_ciphertext_at_rest() {
    assert!(SecretVault::from_key_str("").is_err());
    assert!(SecretVault::from_key_str("not-valid-base64!!!").is_err());
    assert!(SecretVault::from_key_str("dG9vLXNob3J0").is_err()); // < 32 bytes

    // Real server binary must exit non-zero immediately when master key is absent (ADR-0005).
    let server_bin = env!("CARGO_BIN_EXE_account-control-server");
    let out = std::process::Command::new(server_bin)
        .env_remove("ACCOUNT_CONTROL_MASTER_KEY")
        .output()
        .expect("spawn account-control-server without master key");
    assert!(
        !out.status.success(),
        "server binary must fail fast when ACCOUNT_CONTROL_MASTER_KEY is missing"
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("ACCOUNT_CONTROL_MASTER_KEY"),
        "expected missing master key message in stderr, got: {stderr}"
    );

    // Valid 32-byte key encrypts with unique random nonces per write.
    let hex_key = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    let vault = SecretVault::from_key_str(hex_key).unwrap();
    let c1 = vault.encrypt(b"same-secret").unwrap();
    let c2 = vault.encrypt(b"same-secret").unwrap();
    assert_ne!(c1, c2, "unique random 96-bit nonce required per write");
    assert_eq!(vault.decrypt(&c1).unwrap(), b"same-secret");
    assert_eq!(vault.decrypt(&c2).unwrap(), b"same-secret");

    // End-to-end: secrets in SQLite must be ciphertext and HTTP must never leak password.
    let h = TestHarness::new().await;
    let (_persona, proxy, account) = h
        .setup_account("安全测试人设", "checklist", "#E11D48", 18080, "Account Vault")
        .await;

    let (status, raw_proxies) = h.request(Method::GET, "/api/v1/proxies", None).await;
    assert_eq!(status, StatusCode::OK);
    let body_text = String::from_utf8(raw_proxies).unwrap();
    assert!(body_text.contains("\"has_credentials\":true"));
    assert!(
        !body_text.contains("super_secret_pw_18080"),
        "HTTP API must never leak proxy password"
    );

    // Inspect raw SQLite rows directly to verify zero plaintext secrets on disk.
    let raw_conn = Connection::open(&h.db_path).unwrap();
    let proxy_blob: Vec<u8> = raw_conn
        .query_row(
            "SELECT credentials_ciphertext FROM proxy_endpoints WHERE id = ?1",
            [&proxy.id],
            |r| r.get(0),
        )
        .unwrap();
    let proxy_blob_lossy = String::from_utf8_lossy(&proxy_blob);
    assert!(!proxy_blob_lossy.contains("super_secret_pw_18080"));
    assert!(!proxy_blob_lossy.contains("user_18080"));

    let session_blob: Vec<u8> = raw_conn
        .query_row(
            "SELECT storage_state_ciphertext FROM channel_accounts WHERE id = ?1",
            [&account.id],
            |r| r.get(0),
        )
        .unwrap();
    let session_blob_lossy = String::from_utf8_lossy(&session_blob);
    assert!(!session_blob_lossy.contains("xhs_session_secret"));
    assert!(!session_blob_lossy.contains("secret-cookie-"));
}

// =========================================================================
// Test B: Exclusive Proxy Endpoint & Single dev_direct Enforcement (ADR-0003)
// =========================================================================

#[tokio::test]
async fn test_exclusive_proxy_and_single_dev_direct_invariants() {
    let h = TestHarness::new().await;
    let (persona, proxy, _acct1) = h
        .setup_account("人设一", "checklist", "#E11D48", 18081, "Account One")
        .await;

    // Duplicate proxy assignment -> 409 Conflict
    let (status, _) = h
        .request(
            Method::POST,
            "/api/v1/accounts",
            Some(json!({
                "persona_id": persona.id,
                "platform": "xiaohongshu",
                "display_name": "Account Duplicate Proxy",
                "proxy_endpoint_id": proxy.id,
                "is_dev_direct": false
            })),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT);

    // Deleting a bound proxy -> 409 Conflict
    let (status, _) = h
        .request(Method::DELETE, &format!("/api/v1/proxies/{}", proxy.id), None)
        .await;
    assert_eq!(status, StatusCode::CONFLICT);

    // Non-dev_direct without proxy -> 422
    let (status, _) = h
        .request(
            Method::POST,
            "/api/v1/accounts",
            Some(json!({
                "persona_id": persona.id,
                "platform": "xiaohongshu",
                "display_name": "Account No Proxy",
                "is_dev_direct": false
            })),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    // First dev_direct account -> 201 Created
    let dev_acct: ChannelAccount = h
        .json_req(
            Method::POST,
            "/api/v1/accounts",
            Some(json!({
                "persona_id": persona.id,
                "platform": "xiaohongshu",
                "display_name": "Dev Direct 1",
                "is_dev_direct": true
            })),
            StatusCode::CREATED,
        )
        .await;
    assert!(dev_acct.is_dev_direct);
    assert!(dev_acct.proxy_endpoint_id.is_none());

    // Second dev_direct account -> 409 Conflict
    let (status, _) = h
        .request(
            Method::POST,
            "/api/v1/accounts",
            Some(json!({
                "persona_id": persona.id,
                "platform": "xiaohongshu",
                "display_name": "Dev Direct 2",
                "is_dev_direct": true
            })),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
}

// =========================================================================
// Test C: Full Happy Path + Structured Retry + Inline Edit + Jittered Delivery
// =========================================================================

#[tokio::test]
async fn test_full_happy_path_dual_account_inline_edit_and_delivery() {
    let h = TestHarness::new().await;
    let (_, _, acct_a) = h
        .setup_account("成长复盘", "checklist", "#E11D48", 18082, "Account A")
        .await;
    let (_, _, acct_b) = h
        .setup_account("极简实操", "breakdown", "#0284C7", 18083, "Account B")
        .await;

    // Inject 1 malformed JSON response on canonical_writer to prove structured retry works.
    h.ai_state
        .lock()
        .unwrap()
        .canonical_responses
        .push_back("not valid json at all".to_string());

    let brief: Brief = h
        .json_req(
            Method::POST,
            "/api/v1/briefs",
            Some(json!({
                "title": "晨间专注工作流",
                "topic_instruction": "拆解如何用结构化步骤摆脱早起拖延",
                "target_account_ids": [acct_a.id, acct_b.id],
                "require_canonical_review": false
            })),
            StatusCode::CREATED,
        )
        .await;
    assert_eq!(brief.status, BriefStatus::ReadyForReview);
    assert!(brief.canonical_asset.is_some());

    // Review queue must contain both variants with valid media URLs and passing gate reports.
    let queue: Vec<AccountVariant> = h
        .json_req(Method::GET, "/api/v1/review-queue", None, StatusCode::OK)
        .await;
    assert_eq!(queue.len(), 2);
    for v in &queue {
        assert!(v.compliance_report.as_ref().unwrap().passed);
        assert!(v.deduplication_report.as_ref().unwrap().passed);
        assert_eq!(v.image_urls.len(), 4);
    }

    // Verify media file serving returns actual PNG bytes.
    let (media_status, media_bytes) = h
        .request(Method::GET, &queue[0].image_urls[0], None)
        .await;
    assert_eq!(media_status, StatusCode::OK);
    assert_eq!(&media_bytes[..4], &[0x89, b'P', b'N', b'G']);

    // Inline edit variant A -> triggers re-render (version 2) and re-gate.
    let var_a = queue.iter().find(|v| v.account_id == acct_a.id).unwrap();
    let var_b = queue.iter().find(|v| v.account_id == acct_b.id).unwrap();
    let edited_a: AccountVariant = h
        .json_req(
            Method::PATCH,
            &format!("/api/v1/variants/{}", var_a.id),
            Some(json!({
                "title": "晨间深度专注升级指南",
                "template_id": "headline"
            })),
            StatusCode::OK,
        )
        .await;
    assert_eq!(edited_a.title, "晨间深度专注升级指南");
    assert_eq!(edited_a.rendition.as_ref().unwrap().version, 2);
    assert!(edited_a.compliance_report.as_ref().unwrap().passed);

    // Approve both variants -> jittered scheduled deliveries created.
    let del_a: DraftDelivery = h
        .json_req(
            Method::POST,
            &format!("/api/v1/variants/{}/approve", var_a.id),
            Some(json!({})),
            StatusCode::OK,
        )
        .await;
    let del_b: DraftDelivery = h
        .json_req(
            Method::POST,
            &format!("/api/v1/variants/{}/approve", var_b.id),
            Some(json!({})),
            StatusCode::OK,
        )
        .await;
    assert_eq!(del_a.status, DraftDeliveryStatus::Scheduled);
    assert!(del_a.scheduled_at >= h.clock.now() + Duration::seconds(30));
    assert!(del_a.idempotency_key.ends_with(":v2"));
    assert!(del_b.idempotency_key.ends_with(":v1"));

    // Tick before jitter window elapses -> 0 deliveries executed.
    let tick_early: SchedulerTickReport = h
        .json_req(Method::POST, "/api/v1/scheduler/tick", Some(json!({})), StatusCode::OK)
        .await;
    assert_eq!(tick_early.deliveries_processed, 0);

    // Advance clock past jitter window and tick -> both deliver with remote_draft_id.
    h.clock.advance(Duration::seconds(90));
    let tick_due: SchedulerTickReport = h
        .json_req(Method::POST, "/api/v1/scheduler/tick", Some(json!({})), StatusCode::OK)
        .await;
    assert_eq!(tick_due.deliveries_processed, 2);

    let deliveries: Vec<DraftDelivery> = h
        .json_req(Method::GET, "/api/v1/deliveries", None, StatusCode::OK)
        .await;
    assert_eq!(deliveries.len(), 2);
    for d in &deliveries {
        assert_eq!(d.status, DraftDeliveryStatus::Delivered);
        assert!(d.remote_draft_id.is_some());
    }

    // Verify BrowserRunner received exclusive proxies and ai_disclosure_enabled = true.
    let upload_calls: Vec<_> = h
        .browser
        .calls()
        .into_iter()
        .filter(|c| c.operation == BrowserOperation::UploadAndSaveDraft)
        .collect();
    assert_eq!(upload_calls.len(), 2);
    assert_ne!(
        upload_calls[0].proxy.as_ref().unwrap().port,
        upload_calls[1].proxy.as_ref().unwrap().port
    );
    assert!(upload_calls
        .iter()
        .all(|c| c.payload.as_ref().unwrap().ai_disclosure_enabled));
}

// =========================================================================
// Test D: Optional Canonical Review Pause & Approve Resume
// =========================================================================

#[tokio::test]
async fn test_optional_canonical_review_pause_and_resume() {
    let h = TestHarness::new().await;
    let (_, _, acct) = h
        .setup_account("主稿审核人设", "checklist", "#E11D48", 18084, "Account Master")
        .await;

    let brief: Brief = h
        .json_req(
            Method::POST,
            "/api/v1/briefs",
            Some(json!({
                "title": "主稿审核测试",
                "topic_instruction": "测试开启主稿确认开关后的暂停与恢复",
                "target_account_ids": [acct.id],
                "require_canonical_review": true
            })),
            StatusCode::CREATED,
        )
        .await;
    assert_eq!(brief.status, BriefStatus::CanonicalReviewPending);

    let detail_paused: BriefDetailResponse = h
        .json_req(
            Method::GET,
            &format!("/api/v1/briefs/{}", brief.id),
            None,
            StatusCode::OK,
        )
        .await;
    assert!(detail_paused.variants.is_empty());

    let mut edited_canonical = detail_paused.canonical_asset.unwrap();
    edited_canonical.headline = "运营修改后的主稿标题".to_string();

    let detail_resumed: BriefDetailResponse = h
        .json_req(
            Method::POST,
            &format!("/api/v1/briefs/{}/canonical/approve", brief.id),
            Some(json!({ "canonical_asset": edited_canonical })),
            StatusCode::OK,
        )
        .await;
    assert_eq!(detail_resumed.brief.status, BriefStatus::ReadyForReview);
    assert_eq!(
        detail_resumed.canonical_asset.unwrap().headline,
        "运营修改后的主稿标题"
    );
    assert_eq!(detail_resumed.variants.len(), 1);
}

// =========================================================================
// Test E: Compliance + Sibling Dedup Self-Heal + Trailing 30-Day History Window
// =========================================================================

#[tokio::test]
async fn test_compliance_and_dedup_self_heal_and_30_day_history_window() {
    let h = TestHarness::new().await;
    let (_, _, acct_a) = h
        .setup_account("人设甲", "checklist", "#E11D48", 18085, "Account Alpha")
        .await;
    let (_, _, acct_b) = h
        .setup_account("人设乙", "breakdown", "#0284C7", 18086, "Account Beta")
        .await;

    // Configure explicit prohibited rule via HTTP API.
    let _: Value = h
        .json_req(
            Method::PUT,
            "/api/v1/compliance-rules",
            Some(json!({
                "rules": [{
                    "id": "rule-no-magic",
                    "pattern": "稳赚不赔",
                    "is_regex": false,
                    "category": "finance",
                    "description": "No guaranteed returns",
                    "enabled": true
                }]
            })),
            StatusCode::OK,
        )
        .await;

    // Variant A succeeds cleanly; Variant B returns prohibited term + identical copy across all 3 attempts.
    let clean_a = json!({
        "title": "理性定投三步法",
        "body": "记录我坚持三年指数定投的真实仓位管理方法，重点在于纪律和分散风险。",
        "hashtags": ["理财笔记", "指数定投", "资产配置"],
        "template_id": "checklist",
        "cards": [
            {"kind": "cover", "heading": "理性定投三步法", "bullets": [], "body": "三年实盘复盘", "footer": "甲"},
            {"kind": "body", "heading": "先留足应急备用金", "bullets": ["覆盖六个月支出"], "body": "避免低位被迫卖出", "footer": "1"},
            {"kind": "body", "heading": "固定周期分散买入", "bullets": ["拉平持仓成本"], "body": "降低择时情绪波动", "footer": "2"},
            {"kind": "body", "heading": "设置止盈再平衡线", "bullets": ["分批落袋为安"], "body": "守住长期收益", "footer": "3"}
        ]
    })
    .to_string();

    let bad_b = json!({
        "title": "理性定投三步法",
        "body": "稳赚不赔！记录我坚持三年指数定投的真实仓位管理方法，重点在于纪律和分散风险。",
        "hashtags": ["理财笔记", "指数定投", "资产配置"],
        "template_id": "checklist",
        "cards": [
            {"kind": "cover", "heading": "理性定投三步法", "bullets": [], "body": "三年实盘复盘", "footer": "甲"},
            {"kind": "body", "heading": "先留足应急备用金", "bullets": ["覆盖六个月支出"], "body": "避免低位被迫卖出", "footer": "1"},
            {"kind": "body", "heading": "固定周期分散买入", "bullets": ["拉平持仓成本"], "body": "降低择时情绪波动", "footer": "2"},
            {"kind": "body", "heading": "设置止盈再平衡线", "bullets": ["分批落袋为安"], "body": "守住长期收益", "footer": "3"}
        ]
    })
    .to_string();

    {
        let mut guard = h.ai_state.lock().unwrap();
        guard.variant_responses.push_back(clean_a.clone());
        // 3 attempts for Account B (initial + 2 auto-rewrites)
        guard.variant_responses.push_back(bad_b.clone());
        guard.variant_responses.push_back(bad_b.clone());
        guard.variant_responses.push_back(bad_b.clone());
    }

    let brief1: Brief = h
        .json_req(
            Method::POST,
            "/api/v1/briefs",
            Some(json!({
                "title": "定投复盘",
                "topic_instruction": "分享定投纪律",
                "target_account_ids": [acct_a.id, acct_b.id]
            })),
            StatusCode::CREATED,
        )
        .await;

    let detail1: BriefDetailResponse = h
        .json_req(
            Method::GET,
            &format!("/api/v1/briefs/{}", brief1.id),
            None,
            StatusCode::OK,
        )
        .await;
    let var_a = detail1
        .variants
        .iter()
        .find(|v| v.account_id == acct_a.id)
        .unwrap();
    let var_b = detail1
        .variants
        .iter()
        .find(|v| v.account_id == acct_b.id)
        .unwrap();

    assert!(var_a.compliance_report.as_ref().unwrap().passed);
    assert!(var_a.deduplication_report.as_ref().unwrap().passed);

    // Account B exhausted 2 auto-rewrites and entered human_review_pending flagged red!
    assert_eq!(var_b.retry_count, 2);
    assert!(!var_b.compliance_report.as_ref().unwrap().passed);
    assert!(!var_b.deduplication_report.as_ref().unwrap().passed);
    assert!(var_b.deduplication_report.as_ref().unwrap().retries_exhausted);
    assert!(var_b
        .compliance_report
        .as_ref()
        .unwrap()
        .violations
        .iter()
        .any(|v| v.matched.as_deref() == Some("稳赚不赔")));

    // Now deliver Account A's variant at Day 0.
    let _: DraftDelivery = h
        .json_req(
            Method::POST,
            &format!("/api/v1/variants/{}/approve", var_a.id),
            Some(json!({})),
            StatusCode::OK,
        )
        .await;
    h.clock.advance(Duration::seconds(90));
    let _: SchedulerTickReport = h
        .json_req(Method::POST, "/api/v1/scheduler/tick", Some(json!({})), StatusCode::OK)
        .await;

    // Day 15: submit identical copy/cards for Account A -> MUST fail trailing 30-day history dedup!
    h.clock.advance(Duration::days(15));
    *h.renderer.force_identical_pattern.lock().unwrap() = true;
    {
        let mut guard = h.ai_state.lock().unwrap();
        guard.variant_responses.push_back(clean_a.clone());
        guard.variant_responses.push_back(clean_a.clone());
        guard.variant_responses.push_back(clean_a.clone());
    }
    let brief_day15: Brief = h
        .json_req(
            Method::POST,
            "/api/v1/briefs",
            Some(json!({
                "title": "15天后重复测试",
                "topic_instruction": "同号15天内重复检查",
                "target_account_ids": [acct_a.id]
            })),
            StatusCode::CREATED,
        )
        .await;
    let detail_day15: BriefDetailResponse = h
        .json_req(
            Method::GET,
            &format!("/api/v1/briefs/{}", brief_day15.id),
            None,
            StatusCode::OK,
        )
        .await;
    let d15_dedup = detail_day15.variants[0]
        .deduplication_report
        .as_ref()
        .unwrap();
    assert!(
        !d15_dedup.passed,
        "15-day repeat on same account must fail 30-day history dedup"
    );
    assert!(d15_dedup.matches.iter().any(|m| m.scope == "history"));

    // Day 31 (advance 16 more days = 31 days after Day 0 delivery): same content MUST now PASS!
    h.clock.advance(Duration::days(16));
    {
        let mut guard = h.ai_state.lock().unwrap();
        guard.variant_responses.push_back(clean_a.clone());
    }
    let brief_day31: Brief = h
        .json_req(
            Method::POST,
            "/api/v1/briefs",
            Some(json!({
                "title": "31天后窗口外测试",
                "topic_instruction": "超过30天历史窗口",
                "target_account_ids": [acct_a.id]
            })),
            StatusCode::CREATED,
        )
        .await;
    let detail_day31: BriefDetailResponse = h
        .json_req(
            Method::GET,
            &format!("/api/v1/briefs/{}", brief_day31.id),
            None,
            StatusCode::OK,
        )
        .await;
    assert!(
        detail_day31.variants[0]
            .deduplication_report
            .as_ref()
            .unwrap()
            .passed,
        "after 31 days, Day-0 delivery is outside the trailing 30-day window"
    );
}

// =========================================================================
// Test F: Account Quarantine Isolation + Webhook + Clean Resume (ADR-0003)
// =========================================================================

#[tokio::test]
async fn test_account_quarantine_isolation_webhook_and_resume() {
    let h = TestHarness::new().await;
    let (_, _, acct_a) = h
        .setup_account("成长复盘", "checklist", "#E11D48", 18087, "Account A")
        .await;
    let (_, _, acct_b) = h
        .setup_account("极简实操", "breakdown", "#0284C7", 18088, "Account B")
        .await;

    let brief: Brief = h
        .json_req(
            Method::POST,
            "/api/v1/briefs",
            Some(json!({
                "title": "隔离演练",
                "topic_instruction": "验证单号风控不影响兄弟账号",
                "target_account_ids": [acct_a.id, acct_b.id]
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
    for v in &detail.variants {
        let _: DraftDelivery = h
            .json_req(
                Method::POST,
                &format!("/api/v1/variants/{}/approve", v.id),
                Some(json!({})),
                StatusCode::OK,
            )
            .await;
    }

    // Account A hits captcha_required; Account B succeeds.
    let acct_a_id = acct_a.id.clone();
    h.browser.set_handler(move |req| {
        if req.operation == BrowserOperation::UploadAndSaveDraft && req.account_id == acct_a_id {
            return BrowserRunnerResponse {
                ok: false,
                updated_storage_state: None,
                remote_draft_id: None,
                reconcile_status: None,
                canary_checks: None,
                error: Some(BrowserRunnerError {
                    code: RunnerErrorCode::CaptchaRequired,
                    message: "slider verification required".to_string(),
                    screenshot_path: Some("/tmp/captcha.png".to_string()),
                }),
            };
        }
        default_browser_response(req)
    });

    h.clock.advance(Duration::seconds(90));
    let _: SchedulerTickReport = h
        .json_req(Method::POST, "/api/v1/scheduler/tick", Some(json!({})), StatusCode::OK)
        .await;

    let accounts: Vec<ChannelAccount> = h
        .json_req(Method::GET, "/api/v1/accounts", None, StatusCode::OK)
        .await;
    let st_a = accounts.iter().find(|a| a.id == acct_a.id).unwrap();
    let st_b = accounts.iter().find(|a| a.id == acct_b.id).unwrap();
    assert_eq!(st_a.status, ChannelAccountStatus::Quarantined);
    assert_eq!(st_b.status, ChannelAccountStatus::Active);

    let deliveries: Vec<DraftDelivery> = h
        .json_req(Method::GET, "/api/v1/deliveries", None, StatusCode::OK)
        .await;
    let del_a = deliveries.iter().find(|d| d.account_id == acct_a.id).unwrap();
    let del_b = deliveries.iter().find(|d| d.account_id == acct_b.id).unwrap();
    assert_eq!(del_a.status, DraftDeliveryStatus::Scheduled);
    assert_eq!(del_b.status, DraftDeliveryStatus::Delivered);
    assert!(del_b.remote_draft_id.is_some());

    // Webhook must have received AccountQuarantined for Account A.
    let webhooks = h.ai_state.lock().unwrap().webhook_events.clone();
    assert!(webhooks
        .iter()
        .any(|w| w["event_type"] == "AccountQuarantined" && w["account_id"] == acct_a.id));

    // Another tick while Account A is quarantined must NOT execute Account A's frozen delivery.
    let tick_frozen: SchedulerTickReport = h
        .json_req(Method::POST, "/api/v1/scheduler/tick", Some(json!({})), StatusCode::OK)
        .await;
    assert_eq!(tick_frozen.deliveries_processed, 0);

    // Operator resolves quarantine -> restore default handler -> Account A delivers cleanly!
    h.browser.set_handler(default_browser_response);
    let resumed: ChannelAccount = h
        .json_req(
            Method::POST,
            &format!("/api/v1/accounts/{}/quarantine/resolve", acct_a.id),
            Some(json!({})),
            StatusCode::OK,
        )
        .await;
    assert_eq!(resumed.status, ChannelAccountStatus::Active);

    let tick_resumed: SchedulerTickReport = h
        .json_req(Method::POST, "/api/v1/scheduler/tick", Some(json!({})), StatusCode::OK)
        .await;
    assert_eq!(tick_resumed.deliveries_processed, 1);

    let deliveries_after: Vec<DraftDelivery> = h
        .json_req(Method::GET, "/api/v1/deliveries", None, StatusCode::OK)
        .await;
    let del_a_after = deliveries_after
        .iter()
        .find(|d| d.account_id == acct_a.id)
        .unwrap();
    assert_eq!(del_a_after.status, DraftDeliveryStatus::Delivered);
}

// =========================================================================
// Test G: Delivery Reconciliation (found / absent / indeterminate -> manual)
// =========================================================================

#[tokio::test]
async fn test_delivery_reconciliation_found_absent_and_indeterminate_manual() {
    // --- Sub-case 1: submit_ambiguous -> reconcile returns `found` (0 duplicate submits) ---
    {
        let h = TestHarness::new().await;
        let (_, _, acct) = h
            .setup_account("对账人设1", "checklist", "#E11D48", 18090, "Account R1")
            .await;
        let brief: Brief = h
            .json_req(
                Method::POST,
                "/api/v1/briefs",
                Some(json!({
                    "title": "对账存在场景",
                    "topic_instruction": "验证 found 收敛",
                    "target_account_ids": [acct.id]
                })),
                StatusCode::CREATED,
            )
            .await;
        let detail: BriefDetailResponse = h
            .json_req(Method::GET, &format!("/api/v1/briefs/{}", brief.id), None, StatusCode::OK)
            .await;
        let del: DraftDelivery = h
            .json_req(
                Method::POST,
                &format!("/api/v1/variants/{}/approve", detail.variants[0].id),
                Some(json!({})),
                StatusCode::OK,
            )
            .await;

        h.browser.set_handler(|req| match req.operation {
            BrowserOperation::UploadAndSaveDraft => BrowserRunnerResponse {
                ok: false,
                updated_storage_state: None,
                remote_draft_id: None,
                reconcile_status: None,
                canary_checks: None,
                error: Some(BrowserRunnerError {
                    code: RunnerErrorCode::SubmitAmbiguous,
                    message: "timeout waiting for draft save toast".to_string(),
                    screenshot_path: None,
                }),
            },
            BrowserOperation::ReconcileDraft => BrowserRunnerResponse {
                ok: true,
                updated_storage_state: None,
                remote_draft_id: Some("xhs_existing_999".to_string()),
                reconcile_status: Some(ReconcileStatus::Found),
                canary_checks: None,
                error: None,
            },
            _ => default_browser_response(req),
        });

        h.clock.advance(Duration::seconds(90));
        let _: SchedulerTickReport = h
            .json_req(Method::POST, "/api/v1/scheduler/tick", Some(json!({})), StatusCode::OK)
            .await;
        // Now in `ambiguous`; next tick reconciles and marks `delivered`.
        let tick2: SchedulerTickReport = h
            .json_req(Method::POST, "/api/v1/scheduler/tick", Some(json!({})), StatusCode::OK)
            .await;
        assert_eq!(tick2.reconciled_count, 1);

        let deliveries: Vec<DraftDelivery> = h
            .json_req(Method::GET, "/api/v1/deliveries", None, StatusCode::OK)
            .await;
        let d = deliveries.iter().find(|x| x.id == del.id).unwrap();
        assert_eq!(d.status, DraftDeliveryStatus::Delivered);
        assert_eq!(d.remote_draft_id.as_deref(), Some("xhs_existing_999"));

        let submit_count = h
            .browser
            .calls()
            .iter()
            .filter(|c| c.operation == BrowserOperation::UploadAndSaveDraft)
            .count();
        assert_eq!(submit_count, 1, "found draft must NEVER be re-submitted");
    }

    // --- Sub-case 2: submit_ambiguous -> reconcile returns `absent` -> retries and succeeds ---
    {
        let h = TestHarness::new().await;
        let (_, _, acct) = h
            .setup_account("对账人设2", "checklist", "#E11D48", 18091, "Account R2")
            .await;
        let brief: Brief = h
            .json_req(
                Method::POST,
                "/api/v1/briefs",
                Some(json!({
                    "title": "对账缺失重试",
                    "topic_instruction": "验证 absent 后安全重试",
                    "target_account_ids": [acct.id]
                })),
                StatusCode::CREATED,
            )
            .await;
        let detail: BriefDetailResponse = h
            .json_req(Method::GET, &format!("/api/v1/briefs/{}", brief.id), None, StatusCode::OK)
            .await;
        let _: DraftDelivery = h
            .json_req(
                Method::POST,
                &format!("/api/v1/variants/{}/approve", detail.variants[0].id),
                Some(json!({})),
                StatusCode::OK,
            )
            .await;

        let upload_attempts = Arc::new(Mutex::new(0_u32));
        let counter = upload_attempts.clone();
        h.browser.set_handler(move |req| match req.operation {
            BrowserOperation::UploadAndSaveDraft => {
                let mut n = counter.lock().unwrap();
                *n += 1;
                if *n == 1 {
                    BrowserRunnerResponse {
                        ok: false,
                        updated_storage_state: None,
                        remote_draft_id: None,
                        reconcile_status: None,
                        canary_checks: None,
                        error: Some(BrowserRunnerError {
                            code: RunnerErrorCode::SubmitAmbiguous,
                            message: "connection dropped after click".to_string(),
                            screenshot_path: None,
                        }),
                    }
                } else {
                    default_browser_response(req)
                }
            }
            BrowserOperation::ReconcileDraft => BrowserRunnerResponse {
                ok: true,
                updated_storage_state: None,
                remote_draft_id: None,
                reconcile_status: Some(ReconcileStatus::Absent),
                canary_checks: None,
                error: None,
            },
            _ => default_browser_response(req),
        });

        h.clock.advance(Duration::seconds(90));
        let _: SchedulerTickReport = h
            .json_req(Method::POST, "/api/v1/scheduler/tick", Some(json!({})), StatusCode::OK)
            .await;
        // Reconcile -> Absent -> rescheduled with backoff
        let _: SchedulerTickReport = h
            .json_req(Method::POST, "/api/v1/scheduler/tick", Some(json!({})), StatusCode::OK)
            .await;
        // Advance past backoff + jitter -> retry succeeds!
        h.clock.advance(Duration::minutes(10));
        let _: SchedulerTickReport = h
            .json_req(Method::POST, "/api/v1/scheduler/tick", Some(json!({})), StatusCode::OK)
            .await;

        let deliveries: Vec<DraftDelivery> = h
            .json_req(Method::GET, "/api/v1/deliveries", None, StatusCode::OK)
            .await;
        assert_eq!(deliveries[0].status, DraftDeliveryStatus::Delivered);
        assert_eq!(*upload_attempts.lock().unwrap(), 2);
    }

    // --- Sub-case 3: repeated `indeterminate` -> `needs_manual_reconciliation` (0 duplicate submits) ---
    {
        let h = TestHarness::new().await;
        let (_, _, acct) = h
            .setup_account("对账人设3", "checklist", "#E11D48", 18092, "Account R3")
            .await;
        let brief: Brief = h
            .json_req(
                Method::POST,
                "/api/v1/briefs",
                Some(json!({
                    "title": "对账不确定场景",
                    "topic_instruction": "验证 indeterminate 超限转人工",
                    "target_account_ids": [acct.id]
                })),
                StatusCode::CREATED,
            )
            .await;
        let detail: BriefDetailResponse = h
            .json_req(Method::GET, &format!("/api/v1/briefs/{}", brief.id), None, StatusCode::OK)
            .await;
        let del: DraftDelivery = h
            .json_req(
                Method::POST,
                &format!("/api/v1/variants/{}/approve", detail.variants[0].id),
                Some(json!({})),
                StatusCode::OK,
            )
            .await;

        h.browser.set_handler(|req| match req.operation {
            BrowserOperation::UploadAndSaveDraft => BrowserRunnerResponse {
                ok: false,
                updated_storage_state: None,
                remote_draft_id: None,
                reconcile_status: None,
                canary_checks: None,
                error: Some(BrowserRunnerError {
                    code: RunnerErrorCode::SubmitAmbiguous,
                    message: "ambiguous response".to_string(),
                    screenshot_path: None,
                }),
            },
            BrowserOperation::ReconcileDraft => BrowserRunnerResponse {
                ok: true,
                updated_storage_state: None,
                remote_draft_id: None,
                reconcile_status: Some(ReconcileStatus::Indeterminate),
                canary_checks: None,
                error: None,
            },
            _ => default_browser_response(req),
        });

        h.clock.advance(Duration::seconds(90));
        // Tick 1: submit -> ambiguous. Ticks 2, 3, 4: 3 indeterminate probes -> needs_manual_reconciliation.
        for _ in 0..4 {
            let _: SchedulerTickReport = h
                .json_req(Method::POST, "/api/v1/scheduler/tick", Some(json!({})), StatusCode::OK)
                .await;
        }

        let deliveries: Vec<DraftDelivery> = h
            .json_req(Method::GET, "/api/v1/deliveries", None, StatusCode::OK)
            .await;
        assert_eq!(
            deliveries[0].status,
            DraftDeliveryStatus::NeedsManualReconciliation
        );

        let submit_count = h
            .browser
            .calls()
            .iter()
            .filter(|c| c.operation == BrowserOperation::UploadAndSaveDraft)
            .count();
        assert_eq!(
            submit_count, 1,
            "indeterminate reconciliation must NEVER blindly re-submit"
        );

        let webhooks = h.ai_state.lock().unwrap().webhook_events.clone();
        assert!(webhooks
            .iter()
            .any(|w| w["event_type"] == "NeedsManualReconciliation"));

        // Operator manually resolves with remote_draft_id.
        let resolved: DraftDelivery = h
            .json_req(
                Method::POST,
                &format!("/api/v1/deliveries/{}/reconcile", del.id),
                Some(json!({
                    "resolution": "mark_delivered",
                    "remote_draft_id": "xhs_manual_verified_777",
                    "note": "verified visually in creator draft box"
                })),
                StatusCode::OK,
            )
            .await;
        assert_eq!(resolved.status, DraftDeliveryStatus::Delivered);
        assert_eq!(
            resolved.remote_draft_id.as_deref(),
            Some("xhs_manual_verified_777")
        );
    }
}

// =========================================================================
// Test H: Canary Probe (Pass, selector_broken Alert, auth_expired Quarantine, Daily Auto-Trigger)
// =========================================================================

#[tokio::test]
async fn test_canary_probe_pass_selector_broken_and_auth_expired() {
    let h = TestHarness::new().await;
    let (_, _, acct) = h
        .setup_account("金丝雀人设", "checklist", "#E11D48", 18095, "Account Canary")
        .await;

    // 1. Passing CanaryProbe
    let pass_res: CanaryProbeResult = h
        .json_req(
            Method::POST,
            &format!("/api/v1/accounts/{}/canary", acct.id),
            Some(json!({})),
            StatusCode::OK,
        )
        .await;
    assert!(pass_res.ok);
    assert_eq!(pass_res.status, ChannelAccountStatus::Active);

    // 2. Daily automatic CanaryProbe triggered by scheduler_tick after 25h
    h.clock.advance(Duration::hours(25));
    let daily_tick: SchedulerTickReport = h
        .json_req(Method::POST, "/api/v1/scheduler/tick", Some(json!({})), StatusCode::OK)
        .await;
    assert_eq!(daily_tick.canaries_run, 1);

    // 3. selector_broken -> CanaryProbeFailed alert + webhook (account not auth-quarantined)
    h.browser.set_handler(|req| {
        if req.operation == BrowserOperation::VerifySession {
            return BrowserRunnerResponse {
                ok: false,
                updated_storage_state: None,
                remote_draft_id: None,
                reconcile_status: None,
                canary_checks: Some(CanaryChecks {
                    session_valid: true,
                    dom_selectors_ok: false,
                    api_reachable: true,
                    details: "draft save button selector missing".to_string(),
                }),
                error: Some(BrowserRunnerError {
                    code: RunnerErrorCode::SelectorBroken,
                    message: "creator DOM changed".to_string(),
                    screenshot_path: None,
                }),
            };
        }
        default_browser_response(req)
    });
    let dom_fail: CanaryProbeResult = h
        .json_req(
            Method::POST,
            &format!("/api/v1/accounts/{}/canary", acct.id),
            Some(json!({})),
            StatusCode::OK,
        )
        .await;
    assert!(!dom_fail.ok);
    assert_eq!(dom_fail.status, ChannelAccountStatus::Active);

    // 4. auth_expired -> immediate AccountQuarantine + webhook
    h.browser.set_handler(|req| {
        if req.operation == BrowserOperation::VerifySession {
            return BrowserRunnerResponse {
                ok: false,
                updated_storage_state: None,
                remote_draft_id: None,
                reconcile_status: None,
                canary_checks: Some(CanaryChecks {
                    session_valid: false,
                    dom_selectors_ok: false,
                    api_reachable: true,
                    details: "redirected to login page".to_string(),
                }),
                error: Some(BrowserRunnerError {
                    code: RunnerErrorCode::AuthExpired,
                    message: "session cookie expired".to_string(),
                    screenshot_path: None,
                }),
            };
        }
        default_browser_response(req)
    });
    let auth_fail: CanaryProbeResult = h
        .json_req(
            Method::POST,
            &format!("/api/v1/accounts/{}/canary", acct.id),
            Some(json!({})),
            StatusCode::OK,
        )
        .await;
    assert!(!auth_fail.ok);
    assert_eq!(auth_fail.status, ChannelAccountStatus::Quarantined);

    let events: Vec<AuditEvent> = h
        .json_req(Method::GET, "/api/v1/audit-events", None, StatusCode::OK)
        .await;
    assert!(events.iter().any(|e| e.event_type == "CanaryProbeFailed"));
    assert!(events.iter().any(|e| e.event_type == "AccountQuarantined"));
}
