use std::path::{Path, PathBuf};
use std::sync::Arc;

use chrono::{DateTime, Duration, Utc};
use rand::Rng;
use reqwest::Client;
use serde_json::{json, Value};
use tokio::sync::Mutex;
use uuid::Uuid;

use crate::adapter_pack::{
    AdapterPackManifestClient, AdapterPackVerifier, HttpAdapterPackManifestClient,
};
use crate::ai_router::{update_stored_ai_settings, AiRouter, VariantGenerationInput};
use crate::clock::Clock;
use crate::domain::{
    build_idempotency_key, AccountVariant, AccountVariantPayload, AdapterPackStateResponse,
    AppSettingsView, ApproveCanonicalRequest, ApproveVariantRequest, Brief, BriefDetailResponse,
    BriefStatus, BrowserDraftPayload, BrowserOperation, BrowserProxyConfig, BrowserRunnerRequest,
    BrowserRunnerResponse, CanaryProbeResult, CardRenderRequest, ChannelAccount, ChannelAccountStatus,
    ComplianceGateReport, CreateBriefRequest, CredentialResetRequest, CredentialResetResponse,
    DeduplicationGateReport, DraftDelivery, DraftDeliveryStatus, EnvironmentPreflightProbeOutput,
    EnvironmentPreflightReport, EnvironmentPreflightStatus, ExecutionBackend, Persona,
    PlatformRendition, ReconcileDeliveryRequest, ReconcileResolution, ReconcileStatus,
    RejectVariantRequest, RunnerErrorCode, SchedulerTickReport, SignedAdapterPackEnvelope,
    TestAiConnectionRequest, TestAiConnectionResponse, UpdateAppSettingsRequest,
    UpdateChannelAccountRequest, UpdateVariantRequest, VariantStatus, VaultRecoveryStatus,
};
use crate::error::CoreError;
use crate::gates::{
    compute_phash_64, evaluate_compliance_gate, evaluate_deduplication_gate,
    variant_text_for_embedding, DeduplicationThresholds, TextEmbedding,
};
use crate::keyring::{reset_encrypted_credentials, KeyringStore};
use crate::preflight::{
    evaluate_environment_preflight, preflight_needs_refresh, require_ready_preflight,
    EnvironmentPreflightInput,
};
use crate::runners::{BrowserRunner, CardRenderer, CoordinatedBrowserRunner};
use crate::shutdown::ShutdownCoordinator;
use crate::store::{DeliveryReconciliation, LeasedDelivery, Store};

const MAX_GATE_RETRIES: u32 = 2;
const MAX_TRANSIENT_DELIVERY_ATTEMPTS: u32 = 5;
const DELIVERY_LEASE_SAFETY_MARGIN: Duration = Duration::seconds(5);
const DELIVERY_PREPARATION_RETRY_DELAY: Duration = Duration::seconds(30);

#[derive(Debug, Clone)]
pub struct OrchestratorConfig {
    pub media_root_dir: PathBuf,
    pub browser_engine: String,
    pub browser_transport: String,
    pub creator_base_url: String,
    pub max_concurrent_browsers: usize,
    pub per_account_hourly_cap: usize,
    pub jitter_min_secs: i64,
    pub jitter_max_secs: i64,
    pub lease_duration_secs: i64,
    pub max_reconcile_attempts: u32,
    pub dedup_thresholds: DeduplicationThresholds,
    pub alert_webhook_url: Option<String>,
    pub worker_id: String,
    pub preflight_validity_hours: i64,
    pub enforce_preflight_before_exec: bool,
}

impl OrchestratorConfig {
    pub fn from_env(data_dir: &Path) -> Self {
        Self {
            media_root_dir: data_dir.join("media"),
            browser_engine: env_str("XHS_BROWSER_ENGINE", "playwright"),
            browser_transport: env_str("XHS_BROWSER_TRANSPORT", "dom"),
            creator_base_url: env_str("XHS_CREATOR_BASE_URL", "https://creator.xiaohongshu.com"),
            max_concurrent_browsers: env_usize("MAX_CONCURRENT_BROWSERS", 2),
            per_account_hourly_cap: env_usize("PER_ACCOUNT_HOURLY_CAP", 4),
            jitter_min_secs: env_i64("JITTER_MIN_SECS", 30),
            jitter_max_secs: env_i64("JITTER_MAX_SECS", 180),
            lease_duration_secs: env_i64("LEASE_DURATION_SECS", 240),
            max_reconcile_attempts: env_u32("MAX_RECONCILE_ATTEMPTS", 3),
            dedup_thresholds: DeduplicationThresholds {
                max_sibling_cosine: env_f32("DEDUP_MAX_SIBLING_COSINE", 0.75),
                max_history_cosine: env_f32("DEDUP_MAX_HISTORY_COSINE", 0.78),
                min_phash_hamming: env_u32("DEDUP_MIN_PHASH_HAMMING", 8),
            },
            alert_webhook_url: std::env::var("ALERT_WEBHOOK_URL")
                .ok()
                .filter(|s| !s.trim().is_empty()),
            worker_id: format!("worker-{}", Uuid::new_v4()),
            preflight_validity_hours: env_i64("PREFLIGHT_VALIDITY_HOURS", 24),
            enforce_preflight_before_exec: true,
        }
    }
}

fn env_str(key: &str, default: &str) -> String {
    std::env::var(key)
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| default.to_string())
}

fn env_usize(key: &str, default: usize) -> usize {
    std::env::var(key)
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(default)
}

fn env_i64(key: &str, default: i64) -> i64 {
    std::env::var(key)
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(default)
}

fn env_u32(key: &str, default: u32) -> u32 {
    std::env::var(key)
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(default)
}

fn env_f32(key: &str, default: f32) -> f32 {
    std::env::var(key)
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(default)
}

#[derive(Clone)]
pub struct Orchestrator {
    pub store: Store,
    pub ai_router: AiRouter,
    browser_runner: Arc<CoordinatedBrowserRunner>,
    pub card_renderer: Arc<dyn CardRenderer>,
    pub clock: Arc<dyn Clock>,
    pub config: OrchestratorConfig,
    pub adapter_verifier: Arc<AdapterPackVerifier>,
    pub manifest_client: Arc<dyn AdapterPackManifestClient>,
    pub keyring: Option<Arc<dyn KeyringStore>>,
    pub shutdown: ShutdownCoordinator,
    scheduler_lock: Arc<Mutex<()>>,
    webhook_client: Client,
}

impl Orchestrator {
    pub fn new(
        store: Store,
        ai_router: AiRouter,
        browser_runner: Arc<dyn BrowserRunner>,
        card_renderer: Arc<dyn CardRenderer>,
        clock: Arc<dyn Clock>,
        config: OrchestratorConfig,
    ) -> Self {
        let browser_runner = Arc::new(CoordinatedBrowserRunner::new(
            browser_runner,
            config.max_concurrent_browsers,
        ));
        let webhook_client = Client::builder()
            .timeout(std::time::Duration::from_secs(3))
            .build()
            .expect("webhook http client build");
        Self {
            store,
            ai_router,
            browser_runner,
            card_renderer,
            clock,
            config,
            adapter_verifier: Arc::new(AdapterPackVerifier::default()),
            manifest_client: Arc::new(HttpAdapterPackManifestClient::default()),
            keyring: None,
            shutdown: ShutdownCoordinator::new(),
            scheduler_lock: Arc::new(Mutex::new(())),
            webhook_client,
        }
    }

    pub fn with_adapter_verifier(mut self, verifier: Arc<AdapterPackVerifier>) -> Self {
        self.adapter_verifier = verifier;
        self
    }

    pub fn with_manifest_client(mut self, client: Arc<dyn AdapterPackManifestClient>) -> Self {
        self.manifest_client = client;
        self
    }

    pub fn with_keyring(mut self, keyring: Arc<dyn KeyringStore>) -> Self {
        self.keyring = Some(keyring);
        self
    }

    pub fn with_shutdown(mut self, shutdown: ShutdownCoordinator) -> Self {
        self.shutdown = shutdown;
        self
    }

    pub fn startup_recover(&self) -> Result<usize, CoreError> {
        let now = self.clock.now();
        let recovered = self.store.recover_interrupted_deliveries(now, true)?;
        for (delivery_id, account_id, old_status, new_status) in &recovered {
            self.store.record_audit_event(
                "delivery_crash_recovered",
                "draft_delivery",
                delivery_id,
                Some(account_id),
                "warning",
                &format!(
                    "Startup crash recovery transitioned delivery from {} to {}",
                    old_status.as_str(),
                    new_status.as_str()
                ),
                json!({
                    "from": old_status.as_str(),
                    "to": new_status.as_str()
                }),
                now,
            )?;
        }
        Ok(recovered.len())
    }

    // --- Account Management, Environment Preflight, Session, Quarantine & Canary ---

    pub fn update_account(
        &self,
        account_id: &str,
        req: UpdateChannelAccountRequest,
    ) -> Result<ChannelAccount, CoreError> {
        let now = self.clock.now();
        let updated = self.store.update_account(account_id, req, now)?;
        self.store.record_audit_event(
            "account_updated",
            "channel_account",
            account_id,
            Some(account_id),
            "info",
            &format!(
                "Channel account '{}' updated (backend={})",
                updated.display_name,
                updated.execution_backend.as_str()
            ),
            json!({
                "execution_backend": updated.execution_backend.as_str(),
                "external_profile_id": updated.external_profile_id,
                "proxy_endpoint_id": updated.proxy_endpoint_id,
                "is_dev_direct": updated.is_dev_direct,
            }),
            now,
        )?;
        Ok(updated)
    }

    pub fn get_account_preflight(
        &self,
        account_id: &str,
    ) -> Result<Option<EnvironmentPreflightReport>, CoreError> {
        let account = self.store.get_account(account_id)?;
        Ok(account.last_preflight_report)
    }

    pub async fn run_environment_preflight(
        &self,
        account_id: &str,
    ) -> Result<EnvironmentPreflightReport, CoreError> {
        let account = self.store.get_account(account_id)?;
        self.run_preflight_for_account(&account).await
    }

    async fn run_preflight_for_account(
        &self,
        account: &ChannelAccount,
    ) -> Result<EnvironmentPreflightReport, CoreError> {
        let _in_flight = self
            .shutdown
            .try_enter_in_flight()
            .ok_or_else(|| CoreError::Conflict("应用正在退出，已停止新的环境预检任务".to_string()))?;

        let account_id = &account.id;
        let resp = self
            .run_bound_account_browser(account, BrowserOperation::EnvironmentPreflight)
            .await?;
        let now = self.clock.now();

        let probe = if let Some(p) = resp.preflight_probe {
            p
        } else if !resp.ok {
            if let Some(ref err) = resp.error {
                if err.code == RunnerErrorCode::BrowserUnavailable {
                    return Err(CoreError::Runner(format!(
                        "browser_unavailable: {}",
                        err.message
                    )));
                }
            }
            EnvironmentPreflightProbeOutput {
                proxy_reachable: false,
                proxy_error: resp
                    .error
                    .as_ref()
                    .map(|e| format!("{}: {}", e.code, e.message))
                    .or_else(|| Some("环境预检未返回有效探针结果".to_string())),
                ..Default::default()
            }
        } else {
            EnvironmentPreflightProbeOutput {
                proxy_reachable: true,
                ..Default::default()
            }
        };

        let siblings = self.store.list_sibling_preflight_snapshots(account_id)?;
        let report = evaluate_environment_preflight(EnvironmentPreflightInput {
            account,
            probe: &probe,
            sibling_accounts: &siblings,
            checked_at: now,
        });

        self.store.save_account_preflight(account, &report)?;
        self.store.record_audit_event(
            "environment_preflight_completed",
            "channel_account",
            account_id,
            Some(account_id),
            match report.status {
                EnvironmentPreflightStatus::Pass => "info",
                EnvironmentPreflightStatus::Warn => "warning",
                EnvironmentPreflightStatus::Fail => "error",
            },
            &format!(
                "Environment preflight for '{}' finished with status '{}'",
                account.display_name,
                report.status.as_str()
            ),
            json!({
                "status": report.status.as_str(),
                "execution_backend": report.execution_backend.as_str(),
                "observed_egress_ip": report.observed_egress_ip,
                "checks": report.checks,
            }),
            now,
        )?;

        Ok(report)
    }

    async fn ensure_preflight_ready(&self, account: &ChannelAccount) -> Result<(), CoreError> {
        let account = self.store.get_account_for_binding(account)?;
        if preflight_needs_refresh(&account, self.clock.now(), self.preflight_validity())? {
            self.run_preflight_for_account(&account).await?;
            self.verify_preflight_before_browser_start(&account)?;
        }
        Ok(())
    }

    fn verify_preflight_before_browser_start(
        &self,
        account: &ChannelAccount,
    ) -> Result<(), CoreError> {
        let current = self.store.get_account_for_binding(account)?;
        require_ready_preflight(&current, self.clock.now(), self.preflight_validity())
    }

    fn preflight_validity(&self) -> Option<Duration> {
        self.config.enforce_preflight_before_exec
            .then(|| Duration::hours(self.config.preflight_validity_hours.max(1)))
    }

    async fn run_bound_account_browser(
        &self,
        account: &ChannelAccount,
        operation: BrowserOperation,
    ) -> Result<BrowserRunnerResponse, CoreError> {
        let prepared = self
            .browser_runner
            .prepare(
                account.execution_backend,
                account.external_profile_id.as_deref(),
            )
            .await?;
        let current = self.store.get_account_for_binding(account)?;
        let req = self.build_browser_request(&current, operation, None)?;
        if operation == BrowserOperation::OpenInteractiveSession {
            self.verify_preflight_before_browser_start(&current)?;
        }
        let response = prepared.execute(req).await;
        self.store.get_account_for_binding(&current)?;
        response
    }

    pub async fn login_account(&self, account_id: &str) -> Result<ChannelAccount, CoreError> {
        let _in_flight = self
            .shutdown
            .try_enter_in_flight()
            .ok_or_else(|| CoreError::Conflict("应用正在退出，已停止新的登录任务".to_string()))?;

        let account = self.store.get_account(account_id)?;
        self.ensure_preflight_ready(&account).await?;
        let resp = self
            .run_bound_account_browser(&account, BrowserOperation::OpenInteractiveSession)
            .await?;
        let now = self.clock.now();

        if !resp.ok {
            let err_msg = resp
                .error
                .as_ref()
                .map(|e| format!("{}: {}", e.code, e.message))
                .unwrap_or_else(|| "interactive login failed".to_string());
            self.store.record_audit_event(
                "account_login_failed",
                "channel_account",
                account_id,
                Some(account_id),
                "error",
                &err_msg,
                json!({ "error": resp.error }),
                now,
            )?;
            return Err(CoreError::Runner(err_msg));
        }

        self.maybe_save_storage_state(&account, resp.updated_storage_state, now)?;

        self.store.transition_account_status(
            &account,
            ChannelAccountStatus::Active,
            None,
            now,
        )?;
        let updated = self.store.record_canary_result(
            &account,
            true,
            "interactive login verified session",
            now,
        )?;

        self.store.record_audit_event(
            "account_login_succeeded",
            "channel_account",
            account_id,
            Some(account_id),
            "info",
            &format!("Channel account '{}' authenticated and active", updated.display_name),
            json!({ "status": updated.status.as_str() }),
            now,
        )?;
        Ok(updated)
    }

    pub async fn resolve_quarantine(&self, account_id: &str) -> Result<ChannelAccount, CoreError> {
        let _in_flight = self
            .shutdown
            .try_enter_in_flight()
            .ok_or_else(|| CoreError::Conflict("应用正在退出，已停止新的解封任务".to_string()))?;

        let account = self.store.get_account(account_id)?;
        if account.status != ChannelAccountStatus::Quarantined {
            return Err(CoreError::InvalidTransition(format!(
                "channel account '{account_id}' is '{}', not quarantined",
                account.status.as_str()
            )));
        }

        self.ensure_preflight_ready(&account).await?;
        let resp = self
            .run_bound_account_browser(&account, BrowserOperation::OpenInteractiveSession)
            .await?;
        let now = self.clock.now();

        if !resp.ok {
            let err_msg = resp
                .error
                .as_ref()
                .map(|e| format!("{}: {}", e.code, e.message))
                .unwrap_or_else(|| "quarantine takeover failed".to_string());
            return Err(CoreError::Runner(err_msg));
        }

        self.maybe_save_storage_state(&account, resp.updated_storage_state, now)?;

        self.store.transition_account_status(
            &account,
            ChannelAccountStatus::Active,
            None,
            now,
        )?;
        let updated = self.store.record_canary_result(
            &account,
            true,
            "operator resolved quarantine",
            now,
        )?;

        self.store.record_audit_event(
            "account_quarantine_resolved",
            "channel_account",
            account_id,
            Some(account_id),
            "info",
            &format!(
                "Operator resolved quarantine for channel account '{}'; queued deliveries unfrozen",
                updated.display_name
            ),
            json!({ "status": updated.status.as_str() }),
            now,
        )?;
        Ok(updated)
    }

    pub async fn run_canary_probe(&self, account_id: &str) -> Result<CanaryProbeResult, CoreError> {
        let _in_flight = self
            .shutdown
            .try_enter_in_flight()
            .ok_or_else(|| CoreError::Conflict("应用正在退出，已停止新的金丝雀探针任务".to_string()))?;

        let account = self.store.get_account(account_id)?;
        let resp = self
            .run_bound_account_browser(&account, BrowserOperation::VerifySession)
            .await?;
        let now = self.clock.now();

        self.maybe_save_storage_state(&account, resp.updated_storage_state, now)?;

        let checks_passed = resp.ok
            && resp
                .canary_checks
                .as_ref()
                .is_none_or(|c| c.session_valid && c.dom_selectors_ok && c.api_reachable);

        if checks_passed {
            let details = resp
                .canary_checks
                .as_ref()
                .map(|c| c.details.clone())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "canary probe passed".to_string());
            let updated = self
                .store
                .record_canary_result(&account, true, &details, now)?;
            let _ = self.store.record_adapter_pack_canary_outcome(false, now)?;
            self.store.record_audit_event(
                "canary_probe_passed",
                "channel_account",
                account_id,
                Some(account_id),
                "info",
                &format!("Canary probe passed for '{}'", updated.display_name),
                json!({ "canary_checks": resp.canary_checks }),
                now,
            )?;
            return Ok(CanaryProbeResult {
                account_id: updated.id,
                ok: true,
                status: updated.status,
                canary_checks: resp.canary_checks,
                message: Some(details),
            });
        }

        let err_code = resp.error.as_ref().map(|e| e.code);
        let detail_msg = resp
            .error
            .as_ref()
            .map(|e| format!("{}: {}", e.code, e.message))
            .or_else(|| resp.canary_checks.as_ref().map(|c| c.details.clone()))
            .unwrap_or_else(|| "canary probe failed".to_string());

        let mut updated = self
            .store
            .record_canary_result(&account, false, &detail_msg, now)?;

        if err_code == Some(RunnerErrorCode::SelectorBroken) {
            if let Some((from_ver, to_ver)) =
                self.store.record_adapter_pack_canary_outcome(true, now)?
            {
                let rollback_msg = format!(
                    "连续选择器失效达到阈值，已自动将适配器规则包从 {from_ver} 回滚至 {to_ver}"
                );
                self.store.record_audit_event(
                    "adapter_pack_auto_rolled_back",
                    "adapter_pack",
                    &from_ver,
                    Some(account_id),
                    "warning",
                    &rollback_msg,
                    json!({
                        "from_version": from_ver,
                        "to_version": to_ver,
                        "trigger_account_id": account_id,
                    }),
                    now,
                )?;
                self.dispatch_webhook(
                    "AdapterPackAutoRolledBack",
                    Some(account_id),
                    &from_ver,
                    &rollback_msg,
                    json!({
                        "from_version": from_ver,
                        "to_version": to_ver,
                    }),
                )
                .await;
            }
        }

        if err_code.is_some_and(RunnerErrorCode::triggers_quarantine)
            || resp
                .canary_checks
                .as_ref()
                .is_some_and(|c| !c.session_valid)
        {
            updated = self
                .quarantine_account(&updated, &detail_msg, json!({ "source": "canary_probe", "error": resp.error, "canary_checks": resp.canary_checks }))
                .await?;
        } else {
            self.store.record_audit_event(
                "CanaryProbeFailed",
                "channel_account",
                account_id,
                Some(account_id),
                "error",
                &format!(
                    "Canary probe failed for '{}': {}",
                    updated.display_name, detail_msg
                ),
                json!({ "error": resp.error, "canary_checks": resp.canary_checks }),
                now,
            )?;
            self.dispatch_webhook(
                "CanaryProbeFailed",
                Some(account_id),
                account_id,
                &detail_msg,
                json!({ "error": resp.error, "canary_checks": resp.canary_checks }),
            )
            .await;
        }

        Ok(CanaryProbeResult {
            account_id: updated.id,
            ok: false,
            status: updated.status,
            canary_checks: resp.canary_checks,
            message: Some(detail_msg),
        })
    }

    // --- System Settings, Adapter Packs & Vault Recovery ---

    pub fn get_settings(&self) -> Result<AppSettingsView, CoreError> {
        self.ai_router.build_settings_view(&self.store)
    }

    pub fn update_settings(
        &self,
        req: UpdateAppSettingsRequest,
    ) -> Result<AppSettingsView, CoreError> {
        let now = self.clock.now();
        let stored = self.store.update_app_settings(now, |stored, secrets| {
            update_stored_ai_settings(stored, secrets, &req);
            if let Some(url) = req.adspower_api_url {
                let trimmed = url.trim().to_string();
                if !trimmed.is_empty() {
                    stored.adspower_api_url = trimmed;
                }
            }
            if let Some(url) = req.bitbrowser_api_url {
                let trimmed = url.trim().to_string();
                if !trimmed.is_empty() {
                    stored.bitbrowser_api_url = trimmed;
                }
            }
            if let Some(path) = req.browser_executable_path {
                let trimmed = path.trim().to_string();
                stored.browser_executable_path = (!trimmed.is_empty()).then_some(trimmed);
            }
            if let Some(url) = req.adapter_pack_manifest_url {
                let trimmed = url.trim().to_string();
                stored.adapter_pack_manifest_url = (!trimmed.is_empty()).then_some(trimmed);
            }
            if let Some(url) = req.preflight_egress_probe_url {
                let trimmed = url.trim().to_string();
                if !trimmed.is_empty() {
                    stored.preflight_egress_probe_url = trimmed;
                }
            }
        })?;
        self.store.record_audit_event(
            "app_settings_updated",
            "system",
            "app_settings",
            None,
            "info",
            &format!("System settings updated (mode={})", stored.settings_mode.as_str()),
            json!({
                "settings_mode": stored.settings_mode.as_str(),
                "adspower_api_url": stored.adspower_api_url,
                "bitbrowser_api_url": stored.bitbrowser_api_url,
            }),
            now,
        )?;
        self.ai_router.build_settings_view(&self.store)
    }

    pub async fn test_ai_connection(
        &self,
        req: TestAiConnectionRequest,
    ) -> TestAiConnectionResponse {
        self.ai_router.test_connectivity(req, &self.store).await
    }

    pub fn get_adapter_pack_state(&self) -> Result<AdapterPackStateResponse, CoreError> {
        self.store.get_adapter_pack_state()
    }

    pub async fn check_adapter_pack_update(
        &self,
        manifest_url_override: Option<String>,
    ) -> Result<AdapterPackStateResponse, CoreError> {
        let (stored, _) = self.store.load_app_settings()?;
        let url = manifest_url_override
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .or(stored.adapter_pack_manifest_url)
            .ok_or_else(|| {
                CoreError::Validation(
                    "尚未配置规则包更新源 URL，请先在「系统设置」中填写或直接本地导入签名规则包"
                        .to_string(),
                )
            })?;

        let envelope = self.manifest_client.fetch_latest(&url).await?;
        self.import_adapter_pack(envelope)
    }

    pub fn import_adapter_pack(
        &self,
        envelope: SignedAdapterPackEnvelope,
    ) -> Result<AdapterPackStateResponse, CoreError> {
        self.adapter_verifier.verify_envelope(&envelope)?;
        let now = self.clock.now();
        let state = self.store.activate_adapter_pack(&envelope, now)?;
        self.store.record_audit_event(
            "adapter_pack_activated",
            "adapter_pack",
            &envelope.payload.version,
            None,
            "info",
            &format!(
                "Activated verified AdapterPack v{} (key_id={})",
                envelope.payload.version, envelope.key_id
            ),
            json!({
                "version": envelope.payload.version,
                "key_id": envelope.key_id,
                "platform": envelope.payload.platform.as_str(),
            }),
            now,
        )?;
        Ok(state)
    }

    pub fn rollback_adapter_pack(&self) -> Result<AdapterPackStateResponse, CoreError> {
        let now = self.clock.now();
        let (from_ver, to_ver, state) = self.store.rollback_adapter_pack(now)?;
        self.store.record_audit_event(
            "adapter_pack_manual_rolled_back",
            "adapter_pack",
            &from_ver,
            None,
            "warning",
            &format!("Operator manually rolled back AdapterPack from {from_ver} to {to_ver}"),
            json!({
                "from_version": from_ver,
                "to_version": to_ver,
            }),
            now,
        )?;
        Ok(state)
    }

    pub fn get_recovery_status(&self) -> Result<VaultRecoveryStatus, CoreError> {
        Ok(VaultRecoveryStatus {
            recovery_required: self.store.is_recovery_required(),
            reason: self.store.recovery_reason(),
            preserved_counts: self.store.count_preserved_business_records()?,
        })
    }

    pub fn reset_credentials(
        &self,
        req: CredentialResetRequest,
    ) -> Result<CredentialResetResponse, CoreError> {
        if !req.confirm {
            return Err(CoreError::Validation(
                "必须显式确认（confirm: true）才能重置加密凭据".to_string(),
            ));
        }
        let keyring = self.keyring.as_deref().ok_or_else(|| {
            CoreError::Config("当前运行模式未挂载系统凭证库，无法执行在线重置".to_string())
        })?;
        let preserved_counts =
            reset_encrypted_credentials(&self.store, keyring, self.clock.now())?;
        Ok(CredentialResetResponse {
            ok: true,
            message: "已重置主密钥并清除无法解密的旧凭据，全部业务数据与历史记录已完整保留"
                .to_string(),
            preserved_counts,
        })
    }

    // --- Brief, Canonical Asset, Fan-out, Gating & Human Review Gate ---

    pub async fn submit_brief(&self, req: CreateBriefRequest) -> Result<Brief, CoreError> {
        let now = self.clock.now();
        let brief = self.store.create_brief(req, now)?;
        self.store.record_audit_event(
            "brief_submitted",
            "brief",
            &brief.id,
            None,
            "info",
            &format!("Brief '{}' submitted", brief.title),
            json!({ "target_account_ids": brief.target_account_ids }),
            now,
        )?;

        let brief = self.store.update_brief_state(
            &brief.id,
            BriefStatus::CanonicalGenerating,
            None,
            None,
            self.clock.now(),
        )?;

        let canonical = match self.ai_router.generate_canonical_asset(&brief).await {
            Ok(asset) => asset,
            Err(err) => {
                let _ = self.store.update_brief_state(
                    &brief.id,
                    BriefStatus::Failed,
                    None,
                    Some(err.to_string()),
                    self.clock.now(),
                );
                return Err(err);
            }
        };

        if brief.require_canonical_review {
            let paused = self.store.update_brief_state(
                &brief.id,
                BriefStatus::CanonicalReviewPending,
                Some(&canonical),
                None,
                self.clock.now(),
            )?;
            self.store.record_audit_event(
                "canonical_review_pending",
                "brief",
                &paused.id,
                None,
                "info",
                &format!("Brief '{}' paused for canonical asset review", paused.title),
                json!({ "headline": canonical.headline }),
                self.clock.now(),
            )?;
            return Ok(paused);
        }

        let brief = self.store.update_brief_state(
            &brief.id,
            BriefStatus::FanningOut,
            Some(&canonical),
            None,
            self.clock.now(),
        )?;
        self.fan_out_brief(&brief.id).await
    }

    pub async fn approve_canonical(
        &self,
        brief_id: &str,
        req: ApproveCanonicalRequest,
    ) -> Result<BriefDetailResponse, CoreError> {
        let brief = self.store.get_brief(brief_id)?;
        if brief.status != BriefStatus::CanonicalReviewPending {
            return Err(CoreError::InvalidTransition(format!(
                "brief '{brief_id}' is '{}', not canonical_review_pending",
                brief.status.as_str()
            )));
        }

        let canonical = match req.canonical_asset {
            Some(asset) => {
                asset.validate()?;
                asset
            }
            None => brief.canonical_asset.clone().ok_or_else(|| {
                CoreError::Validation("brief has no canonical_asset to approve".to_string())
            })?,
        };

        self.store.update_brief_state(
            brief_id,
            BriefStatus::FanningOut,
            Some(&canonical),
            None,
            self.clock.now(),
        )?;

        self.fan_out_brief(brief_id).await?;
        self.get_brief_detail(brief_id)
    }

    pub fn get_brief_detail(&self, brief_id: &str) -> Result<BriefDetailResponse, CoreError> {
        let brief = self.store.get_brief(brief_id)?;
        let variants = self.store.list_variants_for_brief(brief_id)?;
        let canonical_asset = brief.canonical_asset.clone();
        Ok(BriefDetailResponse {
            brief,
            canonical_asset,
            variants,
        })
    }

    async fn evaluate_variant_deduplication(
        &self,
        brief_id: &str,
        account_id: &str,
        payload: &AccountVariantPayload,
        rendition: &PlatformRendition,
        retry_count: u32,
    ) -> Result<(TextEmbedding, DeduplicationGateReport), CoreError> {
        let text = variant_text_for_embedding(
            &payload.title,
            &payload.body,
            &payload.hashtags,
            &payload.cards,
        );
        let embedding = self.ai_router.embed_text(&text).await?;
        let mut references = self
            .store
            .list_sibling_dedup_refs(brief_id, &rendition.variant_id)?;
        references.extend(self.store.list_account_history_dedup_refs(
            account_id,
            self.clock.now() - Duration::days(30),
            Some(&rendition.variant_id),
        )?);
        let report = evaluate_deduplication_gate(
            &text,
            &embedding,
            &rendition.image_phashes,
            &references,
            self.config.dedup_thresholds,
            retry_count,
            false,
        );
        Ok((embedding, report))
    }

    async fn fan_out_brief(&self, brief_id: &str) -> Result<Brief, CoreError> {
        let brief = self.store.get_brief(brief_id)?;
        let canonical = brief.canonical_asset.clone().ok_or_else(|| {
            CoreError::Validation("brief missing canonical_asset during fan-out".to_string())
        })?;
        let compliance_rules = self.store.list_compliance_rules()?;

        for account_id in &brief.target_account_ids {
            let account = self.store.get_account(account_id)?;
            let persona = self.store.get_persona(&account.persona_id)?;
            let variant_id = Uuid::new_v4().to_string();

            let mut rewrite_feedback: Option<String> = None;
            let mut last_payload: Option<AccountVariantPayload> = None;
            let mut last_compliance: Option<ComplianceGateReport> = None;
            let mut last_dedup: Option<DeduplicationGateReport> = None;
            let mut last_embedding: Option<TextEmbedding> = None;
            let mut final_retry_count = 0_u32;

            for attempt in 0..=MAX_GATE_RETRIES {
                final_retry_count = attempt;
                let payload = self
                    .ai_router
                    .generate_account_variant(VariantGenerationInput {
                        brief: &brief,
                        canonical: &canonical,
                        persona: &persona,
                        account_id: &account.id,
                        account_display_name: &account.display_name,
                        rewrite_feedback: rewrite_feedback.as_deref(),
                        attempt_index: attempt,
                    })
                    .await?;

                let ai_disclosure_enabled = true;
                let now = self.clock.now();
                // Persist variant first so platform_renditions foreign key is satisfied.
                self.store.upsert_variant(
                    &variant_id,
                    &brief.id,
                    &account.id,
                    VariantStatus::Rendering,
                    &payload.title,
                    &payload.body,
                    &payload.hashtags,
                    payload.template_id,
                    &payload.cards,
                    ai_disclosure_enabled,
                    attempt,
                    None,
                    None,
                    None,
                    now,
                )?;

                let rendition = self
                    .render_and_hash_rendition(
                        &variant_id,
                        attempt + 1,
                        account.platform,
                        &persona,
                        &payload,
                        ai_disclosure_enabled,
                    )
                    .await?;

                let compliance_report = evaluate_compliance_gate(
                    &payload,
                    ai_disclosure_enabled,
                    &rendition.rendered_files,
                    &compliance_rules,
                );

                let is_last_attempt = attempt == MAX_GATE_RETRIES;
                let (embedding, prelim_dedup) = self
                    .evaluate_variant_deduplication(
                        &brief.id,
                        &account.id,
                        &payload,
                        &rendition,
                        attempt,
                    )
                    .await?;

                let gates_passed = compliance_report.passed && prelim_dedup.passed;
                let dedup_report = DeduplicationGateReport {
                    retries_exhausted: is_last_attempt && !gates_passed,
                    ..prelim_dedup
                };

                last_payload = Some(payload);
                last_compliance = Some(compliance_report.clone());
                last_dedup = Some(dedup_report.clone());
                last_embedding = Some(embedding);

                if gates_passed {
                    break;
                }

                if !is_last_attempt {
                    let mut fb_parts = Vec::new();
                    if !compliance_report.passed {
                        let msgs: Vec<String> = compliance_report
                            .violations
                            .iter()
                            .map(|v| v.message.clone())
                            .collect();
                        fb_parts.push(format!("Compliance violations: {}", msgs.join("; ")));
                    }
                    if !dedup_report.passed {
                        if let Some(ref reason) = dedup_report.reason {
                            fb_parts.push(format!(
                                "Deduplication collision ({reason}). Differentiate angle, wording, structure, and visual template."
                            ));
                        }
                    }
                    rewrite_feedback = Some(fb_parts.join(" | "));
                    self.store.record_audit_event(
                        "variant_gate_retry",
                        "account_variant",
                        &variant_id,
                        Some(&account.id),
                        "warning",
                        &format!(
                            "Variant for '{}' failed gate on attempt {}; triggering targeted rewrite",
                            account.display_name,
                            attempt + 1
                        ),
                        json!({
                            "attempt": attempt + 1,
                            "feedback": rewrite_feedback,
                        }),
                        self.clock.now(),
                    )?;
                }
            }

            let final_payload = last_payload.expect("at least one generation attempt ran");
            let now = self.clock.now();
            self.store.upsert_variant(
                &variant_id,
                &brief.id,
                &account.id,
                VariantStatus::HumanReviewPending,
                &final_payload.title,
                &final_payload.body,
                &final_payload.hashtags,
                final_payload.template_id,
                &final_payload.cards,
                true,
                final_retry_count,
                last_compliance.as_ref(),
                last_dedup.as_ref(),
                last_embedding.as_ref(),
                now,
            )?;
        }

        let ready = self.store.update_brief_state(
            brief_id,
            BriefStatus::ReadyForReview,
            None,
            None,
            self.clock.now(),
        )?;
        self.store.record_audit_event(
            "brief_ready_for_review",
            "brief",
            &ready.id,
            None,
            "info",
            &format!("Brief '{}' variants rendered and gated for human review", ready.title),
            json!({ "target_count": ready.target_account_ids.len() }),
            self.clock.now(),
        )?;
        Ok(ready)
    }

    pub async fn update_variant_inline(
        &self,
        variant_id: &str,
        req: UpdateVariantRequest,
    ) -> Result<AccountVariant, CoreError> {
        let existing = self.store.get_variant(variant_id)?;
        if existing.status != VariantStatus::HumanReviewPending {
            return Err(CoreError::InvalidTransition(format!(
                "variant '{variant_id}' cannot be edited in status '{}'",
                existing.status.as_str()
            )));
        }

        let account = self.store.get_account(&existing.account_id)?;
        let persona = self.store.get_persona(&account.persona_id)?;
        let payload = AccountVariantPayload {
            title: req.title.unwrap_or(existing.title),
            body: req.body.unwrap_or(existing.body),
            hashtags: req.hashtags.unwrap_or(existing.hashtags),
            template_id: req.template_id.unwrap_or(existing.template_id),
            cards: req.cards.unwrap_or(existing.cards),
        };
        let ai_disclosure_enabled = req
            .ai_disclosure_enabled
            .unwrap_or(existing.ai_disclosure_enabled);

        let next_version = existing
            .rendition
            .as_ref()
            .map(|r| r.version + 1)
            .unwrap_or(1);

        let rendition = self
            .render_and_hash_rendition(
                variant_id,
                next_version,
                account.platform,
                &persona,
                &payload,
                ai_disclosure_enabled,
            )
            .await?;

        let compliance_rules = self.store.list_compliance_rules()?;
        let compliance_report = evaluate_compliance_gate(
            &payload,
            ai_disclosure_enabled,
            &rendition.rendered_files,
            &compliance_rules,
        );

        let (embedding, dedup_report) = self
            .evaluate_variant_deduplication(
                &existing.brief_id,
                &account.id,
                &payload,
                &rendition,
                existing.retry_count,
            )
            .await?;
        let now = self.clock.now();

        let updated = self.store.upsert_variant(
            variant_id,
            &existing.brief_id,
            &existing.account_id,
            VariantStatus::HumanReviewPending,
            &payload.title,
            &payload.body,
            &payload.hashtags,
            payload.template_id,
            &payload.cards,
            ai_disclosure_enabled,
            existing.retry_count,
            Some(&compliance_report),
            Some(&dedup_report),
            Some(&embedding),
            now,
        )?;

        self.store.record_audit_event(
            "variant_edited_inline",
            "account_variant",
            variant_id,
            Some(&existing.account_id),
            "info",
            "Operator edited variant inline and re-rendered rendition",
            json!({
                "rendition_version": next_version,
                "compliance_passed": compliance_report.passed,
                "dedup_passed": dedup_report.passed,
            }),
            now,
        )?;
        Ok(updated)
    }

    pub fn approve_variant(
        &self,
        variant_id: &str,
        req: ApproveVariantRequest,
    ) -> Result<DraftDelivery, CoreError> {
        let variant = self.store.get_variant(variant_id)?;
        if variant.status != VariantStatus::HumanReviewPending {
            return Err(CoreError::InvalidTransition(format!(
                "variant '{variant_id}' must be human_review_pending to approve, got '{}'",
                variant.status.as_str()
            )));
        }
        let rendition = variant.rendition.as_ref().ok_or_else(|| {
            CoreError::Validation(format!(
                "variant '{variant_id}' has no rendered PlatformRendition"
            ))
        })?;

        let now = self.clock.now();
        self.store
            .transition_variant_status(variant_id, VariantStatus::Approved, now)?;

        let jitter_secs = self.sample_jitter_secs();
        let base_time = req.scheduled_after.unwrap_or(now).max(now);
        let scheduled_at = base_time + Duration::seconds(jitter_secs);
        let idempotency_key =
            build_idempotency_key(&variant.account_id, &rendition.id, rendition.version);

        let delivery = self.store.create_delivery(
            &variant.account_id,
            &variant.id,
            &rendition.id,
            &idempotency_key,
            scheduled_at,
            now,
        )?;

        self.store.record_audit_event(
            "variant_approved",
            "draft_delivery",
            &delivery.id,
            Some(&variant.account_id),
            "info",
            &format!(
                "Variant approved and scheduled for draft delivery with {}s jitter",
                jitter_secs
            ),
            json!({
                "variant_id": variant.id,
                "rendition_id": rendition.id,
                "idempotency_key": idempotency_key,
                "scheduled_at": scheduled_at.to_rfc3339(),
            }),
            now,
        )?;

        self.maybe_mark_brief_completed(&variant.brief_id, now)?;
        Ok(delivery)
    }

    pub fn reject_variant(
        &self,
        variant_id: &str,
        req: RejectVariantRequest,
    ) -> Result<AccountVariant, CoreError> {
        let variant = self.store.get_variant(variant_id)?;
        let now = self.clock.now();
        let updated =
            self.store
                .transition_variant_status(variant_id, VariantStatus::Rejected, now)?;
        self.store.record_audit_event(
            "variant_rejected",
            "account_variant",
            variant_id,
            Some(&variant.account_id),
            "info",
            req.reason
                .as_deref()
                .unwrap_or("Operator rejected account variant"),
            json!({ "reason": req.reason }),
            now,
        )?;
        self.maybe_mark_brief_completed(&variant.brief_id, now)?;
        Ok(updated)
    }

    fn maybe_mark_brief_completed(&self, brief_id: &str, now: DateTime<Utc>) -> Result<(), CoreError> {
        let brief = self.store.get_brief(brief_id)?;
        if brief.status != BriefStatus::ReadyForReview {
            return Ok(());
        }
        let variants = self.store.list_variants_for_brief(brief_id)?;
        let all_decided = !variants.is_empty()
            && variants
                .iter()
                .all(|v| matches!(v.status, VariantStatus::Approved | VariantStatus::Rejected));
        if all_decided {
            self.store
                .update_brief_state(brief_id, BriefStatus::Completed, None, None, now)?;
        }
        Ok(())
    }

    // --- Scheduler, Delivery Execution & Reconciliation ---

    pub async fn scheduler_tick(&self) -> Result<SchedulerTickReport, CoreError> {
        let scheduler_tick = Arc::new(self.scheduler_lock.clone().lock_owned().await);
        if self.shutdown.is_shutting_down() {
            return Ok(SchedulerTickReport {
                recovered_count: 0,
                reconciled_count: 0,
                canaries_run: 0,
                deliveries_processed: 0,
            });
        }
        let now = self.clock.now();

        // 1. Recover any expired in-flight leases (crashed worker / hung process).
        let recovered = self.store.recover_interrupted_deliveries(now, false)?;
        for (delivery_id, account_id, old_status, new_status) in &recovered {
            self.store.record_audit_event(
                "delivery_lease_recovered",
                "draft_delivery",
                delivery_id,
                Some(account_id),
                "warning",
                &format!(
                    "Expired lease transitioned delivery from {} to {}",
                    old_status.as_str(),
                    new_status.as_str()
                ),
                json!({
                    "from": old_status.as_str(),
                    "to": new_status.as_str()
                }),
                now,
            )?;
        }

        // 2. Reconcile any `ambiguous` deliveries on active accounts before retrying.
        let ambiguous = self.store.list_ambiguous_deliveries_for_active_accounts()?;
        let mut reconciled_count = 0;
        for delivery in ambiguous {
            let _ = self.reconcile_delivery_via_probe(&delivery).await;
            reconciled_count += 1;
        }

        // 3. Daily read-only Canary Probe for active accounts whose last check is >= 24h old.
        let canary_cutoff = now - Duration::hours(24);
        let due_canaries = self
            .store
            .list_active_accounts_due_for_canary(canary_cutoff)?;
        let mut canaries_run = 0;
        for acct in due_canaries {
            let _ = self.run_canary_probe(&acct.id).await;
            canaries_run += 1;
        }

        // 4. Acquire due `scheduled` leases with per-lease fencing tokens.
        if self.config.lease_duration_secs <= 0 {
            return Err(CoreError::Config(
                "LEASE_DURATION_SECS must be positive".to_string(),
            ));
        }
        let leased = self.store.acquire_due_delivery_leases_with_clock(
            || self.clock.now(),
            &self.config.worker_id,
            self.config.lease_duration_secs,
            self.config.max_concurrent_browsers,
            self.config.per_account_hourly_cap,
        )?;

        let mut handles = Vec::with_capacity(leased.len());
        for leased_item in leased {
            let this = self.clone();
            let scheduler_tick = scheduler_tick.clone();
            handles.push(tokio::spawn(async move {
                // An interrupted HTTP tick must still hold off recovery until the workers stop.
                let _scheduler_tick = scheduler_tick;
                this.execute_leased_delivery(leased_item).await
            }));
        }

        let mut deliveries_processed = 0;
        for handle in handles {
            match handle.await {
                Ok(Ok(())) => deliveries_processed += 1,
                Ok(Err(err)) => tracing::warn!(error = %err, "leased delivery did not complete"),
                Err(err) => tracing::error!(error = %err, "leased delivery worker exited"),
            }
        }

        Ok(SchedulerTickReport {
            recovered_count: recovered.len(),
            reconciled_count,
            canaries_run,
            deliveries_processed,
        })
    }

    pub async fn manual_reconcile_delivery(
        &self,
        delivery_id: &str,
        req: ReconcileDeliveryRequest,
    ) -> Result<DraftDelivery, CoreError> {
        let delivery = self.store.get_delivery(delivery_id)?;
        if !matches!(
            delivery.status,
            DraftDeliveryStatus::Ambiguous | DraftDeliveryStatus::NeedsManualReconciliation
        ) {
            return Err(CoreError::InvalidTransition(format!(
                "delivery '{delivery_id}' in status '{}' cannot be reconciled",
                delivery.status.as_str()
            )));
        }
        let account = self.store.get_account(&delivery.account_id)?;
        let reconciliation = DeliveryReconciliation {
            delivery: &delivery,
            account: &account,
            updated_storage_state: None,
        };
        let resolution = req.resolution.unwrap_or(ReconcileResolution::Probe);
        let now = self.clock.now();

        match resolution {
            ReconcileResolution::Probe => {
                let delivery = if delivery.status == DraftDeliveryStatus::NeedsManualReconciliation {
                    self.store.transition_delivery_for_reconciliation(
                        reconciliation,
                        DraftDeliveryStatus::Ambiguous,
                        None,
                        false,
                        req.note,
                        None,
                        now,
                    )?
                } else {
                    delivery
                };
                self.reconcile_delivery_via_probe(&delivery).await
            }
            ReconcileResolution::MarkDelivered => {
                let remote_id = req.remote_draft_id.filter(|s| !s.trim().is_empty()).ok_or_else(
                    || {
                        CoreError::Validation(
                            "remote_draft_id is required for mark_delivered resolution".to_string(),
                        )
                    },
                )?;
                let updated = self.store.transition_delivery_for_reconciliation(
                    reconciliation,
                    DraftDeliveryStatus::Delivered,
                    Some(remote_id.clone()),
                    false,
                    None,
                    None,
                    now,
                )?;
                self.store.record_audit_event(
                    "delivery_manually_marked_delivered",
                    "draft_delivery",
                    delivery_id,
                    Some(&updated.account_id),
                    "info",
                    &format!("Operator confirmed remote draft '{remote_id}'"),
                    json!({ "remote_draft_id": remote_id, "note": req.note }),
                    now,
                )?;
                Ok(updated)
            }
            ReconcileResolution::MarkAbsentRetry => {
                let updated = self.store.transition_delivery_for_reconciliation(
                    reconciliation,
                    DraftDeliveryStatus::Scheduled,
                    None,
                    false,
                    req.note.clone(),
                    Some(now),
                    now,
                )?;
                self.store.record_audit_event(
                    "delivery_manually_rescheduled",
                    "draft_delivery",
                    delivery_id,
                    Some(&updated.account_id),
                    "info",
                    "Operator confirmed remote draft absent and rescheduled delivery",
                    json!({ "note": req.note }),
                    now,
                )?;
                Ok(updated)
            }
            ReconcileResolution::MarkFailed => {
                let updated = self.store.transition_delivery_for_reconciliation(
                    reconciliation,
                    DraftDeliveryStatus::FailedPermanent,
                    None,
                    false,
                    req.note
                        .clone()
                        .or_else(|| Some("marked failed by operator".to_string())),
                    None,
                    now,
                )?;
                self.store.record_audit_event(
                    "delivery_manually_marked_failed",
                    "draft_delivery",
                    delivery_id,
                    Some(&updated.account_id),
                    "warning",
                    "Operator marked delivery permanently failed",
                    json!({ "note": req.note }),
                    now,
                )?;
                Ok(updated)
            }
        }
    }

    async fn execute_leased_delivery(&self, leased: LeasedDelivery) -> Result<(), CoreError> {
        let LeasedDelivery {
            delivery,
            lease_token,
            lease_expires_at,
        } = &leased;
        let lease_owner = Some(lease_token.as_str());

        let release_for_shutdown = || {
            match self.store.transition_delivery_fenced(
                &delivery.id,
                DraftDeliveryStatus::Scheduled,
                None,
                false,
                false,
                Some("service shutting down; delivery returned to queue".to_string()),
                None,
                true,
                lease_owner,
                self.clock.now(),
            ) {
                Ok(_) | Err(CoreError::Conflict(_)) => Ok(()),
                Err(err) => Err(err),
            }
        };
        let Some(_in_flight) = self.shutdown.try_enter_in_flight() else {
            return release_for_shutdown();
        };

        let account = self.store.get_account(&delivery.account_id)?;
        if account.status != ChannelAccountStatus::Active {
            self.store.transition_delivery_fenced(
                &delivery.id,
                DraftDeliveryStatus::Scheduled,
                None,
                false,
                false,
                Some("account no longer active; delivery returned to queue".to_string()),
                None,
                true,
                lease_owner,
                self.clock.now(),
            )?;
            return Ok(());
        }

        let defer_expired_lease = || {
            self.defer_delivery_before_submit(
                &leased,
                "delivery_lease_window_exhausted",
                "delivery lease safety window exhausted before submission",
            )
        };
        let capped_lease_secs = self
            .config
            .lease_duration_secs
            .min(DELIVERY_LEASE_SAFETY_MARGIN.num_seconds() * 2);
        let safety_margin = Duration::seconds(capped_lease_secs) / 2;
        let Some(lease_stop_at) = lease_expires_at.checked_sub_signed(safety_margin) else {
            return defer_expired_lease();
        };
        let project_deadline = || {
            let sampled_at = tokio::time::Instant::now();
            (lease_stop_at - self.clock.now())
                .to_std()
                .ok()
                .and_then(|remaining| sampled_at.checked_add(remaining))
                .filter(|deadline| sampled_at < *deadline)
        };
        let Some(initial_deadline) = project_deadline() else {
            return defer_expired_lease();
        };
        let lease_deadline = || {
            project_deadline()
                .map(|projected| initial_deadline.min(projected))
                .filter(|deadline| tokio::time::Instant::now() < *deadline)
        };
        match tokio::time::timeout_at(initial_deadline, self.ensure_preflight_ready(&account)).await
        {
            Ok(Ok(())) => {}
            Ok(Err(err)) => {
                return self.defer_delivery_before_submit(
                    &leased,
                    "delivery_blocked_by_preflight",
                    &err.to_string(),
                );
            }
            Err(_) => return defer_expired_lease(),
        }
        if self.shutdown.is_shutting_down() {
            return release_for_shutdown();
        }

        let Some(deadline) = lease_deadline() else {
            return defer_expired_lease();
        };
        let prepared = match tokio::time::timeout_at(
            deadline,
            self.browser_runner.prepare(
                account.execution_backend,
                account.external_profile_id.as_deref(),
            ),
        )
        .await
        {
            Ok(Ok(prepared)) => prepared,
            Ok(Err(err)) => {
                return self.defer_delivery_before_submit(
                    &leased,
                    "delivery_preparation_failed",
                    &err.to_string(),
                );
            }
            Err(_) => return defer_expired_lease(),
        };
        if self.shutdown.is_shutting_down() {
            return release_for_shutdown();
        }

        let account = self.store.get_account_for_binding(&account)?;
        if account.status != ChannelAccountStatus::Active {
            return self.defer_delivery_before_submit(
                &leased,
                "delivery_preparation_failed",
                "account no longer active; delivery returned to queue",
            );
        }
        let variant = self.store.get_variant(&delivery.variant_id)?;
        let rendition = self.store.get_rendition(&delivery.rendition_id)?;

        let image_paths: Vec<String> = rendition
            .rendered_files
            .iter()
            .map(|f| f.path.clone())
            .collect();

        let req = match self.build_browser_request(
            &account,
            BrowserOperation::UploadAndSaveDraft,
            Some(BrowserDraftPayload {
                idempotency_key: delivery.idempotency_key.clone(),
                title: variant.title.clone(),
                body: variant.body.clone(),
                hashtags: variant.hashtags.clone(),
                image_paths,
                ai_disclosure_enabled: rendition.ai_disclosure_enabled,
            }),
        ) {
            Ok(req) => req,
            Err(err) => {
                return self.defer_delivery_before_submit(
                    &leased,
                    "delivery_preparation_failed",
                    &err.to_string(),
                );
            }
        };
        if lease_deadline().is_none() {
            return defer_expired_lease();
        }

        // Persist `uploading` then `submitting` BEFORE invoking the browser runner so an
        // abrupt `kill -9` during `upload_and_save_draft` always recovers to `ambiguous`.
        self.store.transition_delivery_fenced(
            &delivery.id,
            DraftDeliveryStatus::Uploading,
            None,
            false,
            false,
            None,
            None,
            false,
            lease_owner,
            self.clock.now(),
        )?;
        if self.shutdown.is_shutting_down() {
            return release_for_shutdown();
        }
        if lease_deadline().is_none() {
            return defer_expired_lease();
        }
        if let Err(err) = self.store.transition_delivery_to_submitting(
            &leased,
            account.binding_revision,
            self.preflight_validity(),
            || {
                let now = self.clock.now();
                if self.shutdown.is_shutting_down() || lease_deadline().is_none() {
                    return Err(CoreError::Conflict(
                        "delivery admission window closed before submission".to_string(),
                    ));
                }
                Ok(now)
            },
        ) {
            return self.defer_delivery_before_submit(
                &leased,
                "delivery_submission_blocked",
                &err.to_string(),
            );
        }

        let runner_res = if self.shutdown.is_shutting_down() {
            Err(CoreError::Runner(
                "shutdown began before delivery runner started".to_string(),
            ))
        } else if let Some(deadline) = lease_deadline() {
            tokio::select! {
                biased;
                () = tokio::time::sleep_until(deadline) => {
                    Err(CoreError::Runner("delivery runner exceeded lease safety window".to_string()))
                }
                result = prepared.execute(req) => result,
            }
        } else {
            Err(CoreError::Runner(
                "delivery lease safety window exhausted before the runner started".to_string(),
            ))
        };
        let now = self.clock.now();

        let resp = match runner_res {
            Ok(resp) => resp,
            Err(err) => {
                // Unknown process crash / timeout mid-submit -> MUST transition to `ambiguous`!
                self.store.transition_delivery_fenced(
                    &delivery.id,
                    DraftDeliveryStatus::Ambiguous,
                    None,
                    false,
                    false,
                    Some(format!("runner execution failed mid-submit: {err}")),
                    None,
                    true,
                    lease_owner,
                    now,
                )?;
                self.store.record_audit_event(
                    "delivery_ambiguous",
                    "draft_delivery",
                    &delivery.id,
                    Some(&account.id),
                    "warning",
                    &format!("Runner error mid-submit moved delivery to ambiguous: {err}"),
                    json!({ "idempotency_key": delivery.idempotency_key }),
                    now,
                )?;
                return Ok(());
            }
        };

        self.maybe_save_storage_state(&account, resp.updated_storage_state, now)?;

        if resp.ok {
            let remote_id = resp
                .remote_draft_id
                .unwrap_or_else(|| format!("remote_{}", delivery.id));
            self.store.transition_delivery_fenced(
                &delivery.id,
                DraftDeliveryStatus::Delivered,
                Some(remote_id.clone()),
                false,
                false,
                None,
                None,
                true,
                lease_owner,
                now,
            )?;
            self.store.record_audit_event(
                "delivery_succeeded",
                "draft_delivery",
                &delivery.id,
                Some(&account.id),
                "info",
                &format!(
                    "Draft delivered to '{}' with remote_draft_id '{}'",
                    account.display_name, remote_id
                ),
                json!({
                    "remote_draft_id": remote_id,
                    "idempotency_key": delivery.idempotency_key
                }),
                now,
            )?;
            return Ok(());
        }

        let err = resp.error.unwrap_or(crate::domain::BrowserRunnerError {
            code: RunnerErrorCode::SubmitAmbiguous,
            message: "runner returned ok=false without structured error".to_string(),
            screenshot_path: None,
        });

        match err.code {
            RunnerErrorCode::AuthExpired
            | RunnerErrorCode::CaptchaRequired
            | RunnerErrorCode::AccountRisk => {
                let reason = format!("{}: {}", err.code, err.message);
                // Move post-submit interruption to `ambiguous` and quarantine account so
                // remote reconciliation runs before any retry once quarantine is resolved.
                self.store.transition_delivery_fenced(
                    &delivery.id,
                    DraftDeliveryStatus::Ambiguous,
                    None,
                    false,
                    false,
                    Some(reason.clone()),
                    None,
                    true,
                    lease_owner,
                    now,
                )?;
                self.quarantine_account(
                    &account,
                    &reason,
                    json!({
                        "delivery_id": delivery.id,
                        "error_code": err.code.to_string(),
                        "screenshot_path": err.screenshot_path,
                    }),
                )
                .await?;
            }
            RunnerErrorCode::SubmitAmbiguous => {
                self.store.transition_delivery_fenced(
                    &delivery.id,
                    DraftDeliveryStatus::Ambiguous,
                    None,
                    false,
                    false,
                    Some(format!("{}: {}", err.code, err.message)),
                    None,
                    true,
                    lease_owner,
                    now,
                )?;
                self.store.record_audit_event(
                    "delivery_ambiguous",
                    "draft_delivery",
                    &delivery.id,
                    Some(&account.id),
                    "warning",
                    &format!("Submit ambiguous; reconciliation required: {}", err.message),
                    json!({ "idempotency_key": delivery.idempotency_key }),
                    now,
                )?;
            }
            RunnerErrorCode::TransientNetwork => {
                let updated_attempts = delivery.attempt_count + 1;
                if updated_attempts >= MAX_TRANSIENT_DELIVERY_ATTEMPTS {
                    self.store.transition_delivery_fenced(
                        &delivery.id,
                        DraftDeliveryStatus::FailedPermanent,
                        None,
                        false,
                        false,
                        Some(format!("transient retries exhausted: {}", err.message)),
                        None,
                        true,
                        lease_owner,
                        now,
                    )?;
                } else {
                    self.store.transition_delivery_fenced(
                        &delivery.id,
                        DraftDeliveryStatus::Ambiguous,
                        None,
                        false,
                        false,
                        Some(format!("{}: {}", err.code, err.message)),
                        None,
                        true,
                        lease_owner,
                        now,
                    )?;
                }
                self.store.record_audit_event(
                    "delivery_transient_retry",
                    "draft_delivery",
                    &delivery.id,
                    Some(&account.id),
                    "warning",
                    &format!("Transient network error moved delivery to ambiguous for reconciliation: {}", err.message),
                    json!({ "attempt": updated_attempts }),
                    now,
                )?;
            }
            RunnerErrorCode::SelectorBroken => {
                let msg = format!("{}: {}", err.code, err.message);
                self.store.transition_delivery_fenced(
                    &delivery.id,
                    DraftDeliveryStatus::FailedPermanent,
                    None,
                    false,
                    false,
                    Some(msg.clone()),
                    None,
                    true,
                    lease_owner,
                    now,
                )?;
                self.store.record_audit_event(
                    "selector_broken",
                    "draft_delivery",
                    &delivery.id,
                    Some(&account.id),
                    "error",
                    &msg,
                    json!({ "screenshot_path": err.screenshot_path }),
                    now,
                )?;
                self.dispatch_webhook(
                    "CanaryProbeFailed",
                    Some(&account.id),
                    &delivery.id,
                    &msg,
                    json!({ "error_code": "selector_broken" }),
                )
                .await;
            }
            RunnerErrorCode::InvalidInput => {
                let msg = format!("{}: {}", err.code, err.message);
                self.store.transition_delivery_fenced(
                    &delivery.id,
                    DraftDeliveryStatus::FailedPermanent,
                    None,
                    false,
                    false,
                    Some(msg.clone()),
                    None,
                    true,
                    lease_owner,
                    now,
                )?;
                self.store.record_audit_event(
                    "delivery_failed_permanent",
                    "draft_delivery",
                    &delivery.id,
                    Some(&account.id),
                    "error",
                    &msg,
                    json!({ "error_code": "invalid_input" }),
                    now,
                )?;
            }
            RunnerErrorCode::BrowserUnavailable => {
                let msg = format!(
                    "browser_unavailable: {}（请安装 Chrome/Edge 或切换至 AdsPower / 比特浏览器执行后端）",
                    err.message
                );
                self.store.transition_delivery_fenced(
                    &delivery.id,
                    DraftDeliveryStatus::Ambiguous,
                    None,
                    false,
                    false,
                    Some(msg.clone()),
                    None,
                    true,
                    lease_owner,
                    now,
                )?;
                self.store.record_audit_event(
                    "browser_unavailable",
                    "draft_delivery",
                    &delivery.id,
                    Some(&account.id),
                    "error",
                    &msg,
                    json!({ "error_code": "browser_unavailable" }),
                    now,
                )?;
            }
        }

        Ok(())
    }

    fn defer_delivery_before_submit(
        &self,
        leased: &LeasedDelivery,
        event_type: &str,
        reason: &str,
    ) -> Result<(), CoreError> {
        let now = self.clock.now();
        let delivery = &leased.delivery;
        self.store.transition_delivery_fenced(
            &delivery.id,
            DraftDeliveryStatus::Scheduled,
            None,
            false,
            false,
            Some(reason.to_string()),
            Some(now + DELIVERY_PREPARATION_RETRY_DELAY),
            true,
            Some(&leased.lease_token),
            now,
        )?;
        self.store.record_audit_event(
            event_type,
            "draft_delivery",
            &delivery.id,
            Some(&delivery.account_id),
            "error",
            reason,
            json!({ "idempotency_key": delivery.idempotency_key }),
            now,
        )?;
        Ok(())
    }

    async fn reconcile_delivery_via_probe(
        &self,
        delivery: &DraftDelivery,
    ) -> Result<DraftDelivery, CoreError> {
        let _in_flight = self
            .shutdown
            .try_enter_in_flight()
            .ok_or_else(|| CoreError::Conflict("应用正在退出，已暂停对账任务".to_string()))?;

        let account = self.store.get_account(&delivery.account_id)?;
        let prepared = self
            .browser_runner
            .prepare(account.execution_backend, account.external_profile_id.as_deref())
            .await?;
        let account = self.store.get_account_for_binding(&account)?;
        self.store.ensure_delivery_reconciliation_current(delivery, &account)?;
        let variant = self.store.get_variant(&delivery.variant_id)?;
        let rendition = self.store.get_rendition(&delivery.rendition_id)?;

        let req = self.build_browser_request(
            &account,
            BrowserOperation::ReconcileDraft,
            Some(BrowserDraftPayload {
                idempotency_key: delivery.idempotency_key.clone(),
                title: variant.title.clone(),
                body: variant.body.clone(),
                hashtags: variant.hashtags.clone(),
                image_paths: rendition
                    .rendered_files
                    .iter()
                    .map(|f| f.path.clone())
                    .collect(),
                ai_disclosure_enabled: rendition.ai_disclosure_enabled,
            }),
        )?;

        let resp_res = prepared.execute(req).await;
        let now = self.clock.now();
        let response = resp_res.as_ref().ok();
        let reconciliation = DeliveryReconciliation {
            delivery,
            account: &account,
            updated_storage_state: response.and_then(|resp| resp.updated_storage_state.as_ref()),
        };

        if let Some(err) = response
            .and_then(|resp| resp.error.as_ref())
            .filter(|err| err.code.triggers_quarantine())
        {
            let reason = format!("{}: {}", err.code, err.message);
            let updated = self.store.quarantine_account_for_reconciliation(
                reconciliation,
                reason.clone(),
                now,
            )?;
            self.record_account_quarantine(
                &account,
                &reason,
                json!({ "delivery_id": delivery.id, "source": "reconcile_draft" }),
                now,
            )
            .await?;
            return Ok(updated);
        }

        let status = match &resp_res {
            Ok(resp) if resp.ok => resp
                .reconcile_status
                .unwrap_or(ReconcileStatus::Indeterminate),
            _ => ReconcileStatus::Indeterminate,
        };

        match status {
            ReconcileStatus::Found => {
                let remote_id = response
                    .and_then(|r| r.remote_draft_id.clone())
                    .unwrap_or_else(|| format!("reconciled_{}", delivery.id));
                let updated = self.store.transition_delivery_for_reconciliation(
                    reconciliation,
                    DraftDeliveryStatus::Delivered,
                    Some(remote_id.clone()),
                    true,
                    None,
                    None,
                    now,
                )?;
                self.store.record_audit_event(
                    "delivery_reconciled_found",
                    "draft_delivery",
                    &delivery.id,
                    Some(&account.id),
                    "info",
                    &format!(
                        "Delivery reconciliation confirmed remote draft '{}' already exists (0 duplicate submits)",
                        remote_id
                    ),
                    json!({
                        "remote_draft_id": remote_id,
                        "idempotency_key": delivery.idempotency_key
                    }),
                    now,
                )?;
                Ok(updated)
            }
            ReconcileStatus::Absent => {
                let backoff = self.backoff_with_jitter(delivery.attempt_count.max(1));
                let updated = self.store.transition_delivery_for_reconciliation(
                    reconciliation,
                    DraftDeliveryStatus::Scheduled,
                    None,
                    true,
                    Some("reconciliation confirmed draft absent; rescheduled for retry".to_string()),
                    Some(now + backoff),
                    now,
                )?;
                self.store.record_audit_event(
                    "delivery_reconciled_absent",
                    "draft_delivery",
                    &delivery.id,
                    Some(&account.id),
                    "info",
                    "Delivery reconciliation confirmed remote draft absent; safely rescheduled",
                    json!({
                        "idempotency_key": delivery.idempotency_key,
                        "scheduled_at": updated.scheduled_at.to_rfc3339()
                    }),
                    now,
                )?;
                Ok(updated)
            }
            ReconcileStatus::Indeterminate => {
                let next_reconcile_attempts = delivery.reconcile_attempts + 1;
                let err_detail = match &resp_res {
                    Ok(r) => r
                        .error
                        .as_ref()
                        .map(|e| format!("{}: {}", e.code, e.message))
                        .unwrap_or_else(|| "reconciliation returned indeterminate".to_string()),
                    Err(e) => format!("reconcile runner error: {e}"),
                };

                if next_reconcile_attempts >= self.config.max_reconcile_attempts {
                    let updated = self.store.transition_delivery_for_reconciliation(
                        reconciliation,
                        DraftDeliveryStatus::NeedsManualReconciliation,
                        None,
                        true,
                        Some(format!(
                            "reconciliation indeterminate after {} attempts ({}); manual check required",
                            next_reconcile_attempts, err_detail
                        )),
                        None,
                        now,
                    )?;
                    self.store.record_audit_event(
                        "NeedsManualReconciliation",
                        "draft_delivery",
                        &delivery.id,
                        Some(&account.id),
                        "error",
                        &format!(
                            "Delivery '{}' halted in needs_manual_reconciliation after {} indeterminate probes",
                            delivery.id, next_reconcile_attempts
                        ),
                        json!({
                            "idempotency_key": delivery.idempotency_key,
                            "reconcile_attempts": next_reconcile_attempts,
                            "detail": err_detail
                        }),
                        now,
                    )?;
                    self.dispatch_webhook(
                        "NeedsManualReconciliation",
                        Some(&account.id),
                        &delivery.id,
                        &format!(
                            "Draft delivery {} requires manual reconciliation: {}",
                            delivery.id, err_detail
                        ),
                        json!({
                            "idempotency_key": delivery.idempotency_key,
                            "reconcile_attempts": next_reconcile_attempts
                        }),
                    )
                    .await;
                    Ok(updated)
                } else {
                    let updated = self.store.transition_delivery_for_reconciliation(
                        reconciliation,
                        DraftDeliveryStatus::Ambiguous,
                        None,
                        true,
                        Some(err_detail.clone()),
                        None,
                        now,
                    )?;
                    self.store.record_audit_event(
                        "delivery_reconcile_indeterminate",
                        "draft_delivery",
                        &delivery.id,
                        Some(&account.id),
                        "warning",
                        &format!(
                            "Reconciliation probe {}/{} indeterminate: {}",
                            next_reconcile_attempts, self.config.max_reconcile_attempts, err_detail
                        ),
                        json!({ "reconcile_attempts": next_reconcile_attempts }),
                        now,
                    )?;
                    Ok(updated)
                }
            }
        }
    }

    async fn quarantine_account(
        &self,
        account: &ChannelAccount,
        reason: &str,
        details: Value,
    ) -> Result<ChannelAccount, CoreError> {
        let now = self.clock.now();
        let updated = self.store.transition_account_status(
            account,
            ChannelAccountStatus::Quarantined,
            Some(reason.to_string()),
            now,
        )?;
        self.record_account_quarantine(account, reason, details, now).await?;
        Ok(updated)
    }

    async fn record_account_quarantine(
        &self,
        account: &ChannelAccount,
        reason: &str,
        details: Value,
        now: DateTime<Utc>,
    ) -> Result<(), CoreError> {
        self.store.record_audit_event(
            "AccountQuarantined",
            "channel_account",
            &account.id,
            Some(&account.id),
            "error",
            &format!(
                "Channel account '{}' quarantined: {}",
                account.display_name, reason
            ),
            details.clone(),
            now,
        )?;
        self.dispatch_webhook(
            "AccountQuarantined",
            Some(&account.id),
            &account.id,
            &format!("Account '{}' quarantined: {}", account.display_name, reason),
            details,
        )
        .await;
        Ok(())
    }

    async fn dispatch_webhook(
        &self,
        event_type: &str,
        account_id: Option<&str>,
        entity_id: &str,
        message: &str,
        details: Value,
    ) {
        let Some(ref url) = self.config.alert_webhook_url else {
            return;
        };
        let now = self.clock.now();
        let body = json!({
            "event_type": event_type,
            "account_id": account_id,
            "entity_id": entity_id,
            "message": message,
            "timestamp": now.to_rfc3339(),
            "details": details,
        });
        match self.webhook_client.post(url).json(&body).send().await {
            Ok(resp) if resp.status().is_success() => {
                let _ = self.store.record_audit_event(
                    "webhook_dispatched",
                    "webhook",
                    entity_id,
                    account_id,
                    "info",
                    &format!("Dispatched webhook '{event_type}'"),
                    json!({ "url": url, "status": resp.status().as_u16() }),
                    now,
                );
            }
            Ok(resp) => {
                let _ = self.store.record_audit_event(
                    "webhook_failed",
                    "webhook",
                    entity_id,
                    account_id,
                    "warning",
                    &format!("Webhook '{event_type}' returned HTTP {}", resp.status()),
                    json!({ "url": url, "status": resp.status().as_u16() }),
                    now,
                );
            }
            Err(err) => {
                let _ = self.store.record_audit_event(
                    "webhook_failed",
                    "webhook",
                    entity_id,
                    account_id,
                    "warning",
                    &format!("Webhook '{event_type}' failed: {err}"),
                    json!({ "url": url }),
                    now,
                );
            }
        }
    }

    async fn render_and_hash_rendition(
        &self,
        variant_id: &str,
        version: u32,
        platform: crate::domain::Platform,
        persona: &Persona,
        payload: &AccountVariantPayload,
        ai_disclosure_enabled: bool,
    ) -> Result<PlatformRendition, CoreError> {
        let rendition_id = Uuid::new_v4().to_string();
        let output_dir = self.config.media_root_dir.join(&rendition_id);
        std::fs::create_dir_all(&output_dir)?;

        let req = CardRenderRequest {
            rendition_id: rendition_id.clone(),
            platform,
            template_id: payload.template_id,
            persona_style: persona.style_config.clone(),
            cards: payload.cards.clone(),
            output_dir: output_dir.to_string_lossy().to_string(),
        };

        let resp = self.card_renderer.render(req).await?;
        if !resp.ok {
            let err_msg = resp
                .error
                .map(|e| format!("{}: {}", e.code, e.message))
                .unwrap_or_else(|| "card renderer returned ok=false".to_string());
            return Err(CoreError::Runner(err_msg));
        }

        let mut phashes = Vec::with_capacity(resp.rendered_files.len());
        let mut image_urls = Vec::with_capacity(resp.rendered_files.len());
        let mut safe_zone_ok = true;
        let mut overflow_detected = false;

        for file in &resp.rendered_files {
            safe_zone_ok &= file.safe_zone_ok;
            overflow_detected |= file.overflow_detected;
            let hash = compute_phash_64(Path::new(&file.path))?;
            phashes.push(hash);
            if let Some(fname) = Path::new(&file.path).file_name().and_then(|n| n.to_str()) {
                image_urls.push(format!("/api/v1/media/{rendition_id}/{fname}"));
            }
        }

        let rendition = PlatformRendition {
            id: rendition_id,
            variant_id: variant_id.to_string(),
            version,
            platform,
            template_id: payload.template_id,
            ai_disclosure_enabled,
            image_urls,
            rendered_files: resp.rendered_files,
            safe_zone_ok,
            overflow_detected,
            image_phashes: phashes,
            output_dir: output_dir.to_string_lossy().to_string(),
            created_at: self.clock.now(),
        };

        self.store.save_rendition(&rendition)
    }

    fn build_browser_request(
        &self,
        account: &ChannelAccount,
        operation: BrowserOperation,
        payload: Option<BrowserDraftPayload>,
    ) -> Result<BrowserRunnerRequest, CoreError> {
        let active_pack = self.store.get_active_adapter_pack()?;
        let (stored_settings, _) = self.store.load_app_settings()?;
        if account.execution_backend.is_external_antidetect() {
            self.store.get_account_for_binding(account)?;
        }

        let (proxy, storage_state, external_profile_id, backend_api_url, browser_executable_path) =
            match account.execution_backend {
                ExecutionBackend::BuiltinBrowser => (
                    self.resolve_browser_proxy(account)?,
                    self.store.get_account_storage_state(account)?,
                    None,
                    None,
                    stored_settings.browser_executable_path,
                ),
                ExecutionBackend::Adspower => (
                    None,
                    None,
                    account.external_profile_id.clone(),
                    Some(stored_settings.adspower_api_url),
                    None,
                ),
                ExecutionBackend::Bitbrowser => (
                    None,
                    None,
                    account.external_profile_id.clone(),
                    Some(stored_settings.bitbrowser_api_url),
                    None,
                ),
            };

        let egress_probe_url = if operation == BrowserOperation::EnvironmentPreflight {
            Some(stored_settings.preflight_egress_probe_url)
        } else {
            None
        };

        Ok(BrowserRunnerRequest {
            operation,
            account_id: account.id.clone(),
            platform: account.platform,
            execution_backend: account.execution_backend,
            external_profile_id,
            backend_api_url,
            browser_executable_path,
            engine: self.config.browser_engine.clone(),
            transport: self.config.browser_transport.clone(),
            base_url: self.config.creator_base_url.clone(),
            proxy,
            storage_state,
            payload,
            adapter_pack: Some(active_pack),
            egress_probe_url,
            timeout_ms: None,
        })
    }

    fn maybe_save_storage_state(
        &self,
        account: &ChannelAccount,
        state: Option<Value>,
        now: DateTime<Utc>,
    ) -> Result<(), CoreError> {
        if account.execution_backend.is_external_antidetect() {
            return Ok(());
        }
        if let Some(val) = state {
            self.store
                .save_account_storage_state(account, &val, now)?;
        }
        Ok(())
    }

    fn resolve_browser_proxy(
        &self,
        account: &ChannelAccount,
    ) -> Result<Option<BrowserProxyConfig>, CoreError> {
        if account.execution_backend.is_external_antidetect() || account.is_dev_direct {
            return Ok(None);
        }
        let proxy_id = account.proxy_endpoint_id.as_deref().ok_or_else(|| {
            CoreError::Validation(format!(
                "refusing remote execution for account '{}' without bound ProxyEndpoint (ADR-0003)",
                account.id
            ))
        })?;
        let (endpoint, creds) = self.store.get_proxy_with_credentials(proxy_id)?;
        Ok(Some(BrowserProxyConfig {
            scheme: endpoint.scheme,
            host: endpoint.host,
            port: endpoint.port,
            username: creds.as_ref().and_then(|c| c.username.clone()),
            password: creds.as_ref().and_then(|c| c.password.clone()),
        }))
    }

    fn sample_jitter_secs(&self) -> i64 {
        let min = self.config.jitter_min_secs.max(0);
        let max = self.config.jitter_max_secs.max(min);
        if min == max {
            min
        } else {
            rand::thread_rng().gen_range(min..=max)
        }
    }

    fn backoff_with_jitter(&self, attempt: u32) -> Duration {
        let exp_secs = 30_i64.saturating_mul(1_i64 << attempt.min(6));
        let jitter = self.sample_jitter_secs();
        Duration::seconds(exp_secs + jitter)
    }
}
