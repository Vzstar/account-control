use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use account_control_core::ai_router::{AiEnvOverrides, AiRouter};
use account_control_core::api::build_router_with_auth;
use account_control_core::auth::AuthConfig;
use account_control_core::clock::SystemClock;
use account_control_core::error::CoreError;
use account_control_core::keyring::{
    bootstrap_store_with_keyring, BootstrapVaultResult, KeyringStore, WindowsCredentialKeyring,
};
use account_control_core::orchestrator::{Orchestrator, OrchestratorConfig};
use account_control_core::runners::{CommandSpec, SubprocessBrowserRunner, SubprocessCardRenderer};
use account_control_core::shutdown::{ShutdownCoordinator, ShutdownReport};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use tokio::sync::{oneshot, Mutex, Notify};
use tokio::task::JoinHandle;
use tracing::{error, info, warn};

const BROWSER_TIMEOUT: Duration = Duration::from_secs(180);
const CARD_RENDER_TIMEOUT: Duration = Duration::from_secs(60);
const DEFAULT_DEV_SIDECAR_REL: &str = "web/packages/sidecar/dist/sidecar.cjs";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DesktopBootstrapPayload {
    pub api_base_url: String,
    pub session_token: String,
    pub media_token: String,
    pub recovery_required: bool,
    pub recovery_reason: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ResolvedSidecarRuntime {
    pub browser_spec: CommandSpec,
    pub card_renderer_spec: CommandSpec,
    pub font_dir: Option<PathBuf>,
    pub using_bundled_runtime: bool,
}

#[derive(Debug, Clone)]
pub struct DesktopRuntimeConfig {
    pub data_dir: PathBuf,
    pub resource_dir: Option<PathBuf>,
    pub scheduler_tick_interval: Duration,
}

impl DesktopRuntimeConfig {
    pub fn from_desktop_paths(
        app_data_dir: Option<&Path>,
        resource_dir: Option<PathBuf>,
    ) -> Self {
        let tick_secs = std::env::var("SCHEDULER_TICK_INTERVAL_SECS")
            .ok()
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(5)
            .max(1);
        Self {
            data_dir: resolve_data_dir(app_data_dir),
            resource_dir,
            scheduler_tick_interval: Duration::from_secs(tick_secs),
        }
    }
}

pub fn resolve_data_dir(app_data_dir: Option<&Path>) -> PathBuf {
    if let Ok(override_dir) = std::env::var("ACCOUNT_CONTROL_DATA_DIR") {
        let trimmed = override_dir.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    if let Some(base) = app_data_dir {
        return base.join("data");
    }
    PathBuf::from("./data")
}

pub fn resolve_sidecar_commands(resource_dir: Option<&Path>) -> ResolvedSidecarRuntime {
    if let Some(res_dir) = resource_dir {
        let runtime_dir = res_dir.join("runtime");
        let node_bin_name = if cfg!(windows) { "node.exe" } else { "node" };
        let bundled_node = runtime_dir.join("node").join(node_bin_name);
        let bundled_sidecar = runtime_dir.join("sidecar").join("sidecar.cjs");
        let bundled_fonts = runtime_dir.join("fonts");

        if bundled_node.is_file() && bundled_sidecar.is_file() {
            let program = bundled_node.to_string_lossy().into_owned();
            let sidecar_entry = bundled_sidecar.to_string_lossy().into_owned();
            return ResolvedSidecarRuntime {
                browser_spec: CommandSpec {
                    program: program.clone(),
                    args: vec![sidecar_entry.clone(), "browser".to_string()],
                    timeout: BROWSER_TIMEOUT,
                },
                card_renderer_spec: CommandSpec {
                    program,
                    args: vec![sidecar_entry, "card-render".to_string()],
                    timeout: CARD_RENDER_TIMEOUT,
                },
                font_dir: bundled_fonts.is_dir().then_some(bundled_fonts),
                using_bundled_runtime: true,
            };
        }
    }

    let dev_sidecar = locate_dev_sidecar_entry();
    let dev_fonts = dev_sidecar
        .parent()
        .map(|p| p.join("fonts"))
        .filter(|p| p.is_dir());
    let sidecar_str = dev_sidecar.to_string_lossy().into_owned();

    ResolvedSidecarRuntime {
        browser_spec: CommandSpec {
            program: "node".to_string(),
            args: vec![sidecar_str.clone(), "browser".to_string()],
            timeout: BROWSER_TIMEOUT,
        },
        card_renderer_spec: CommandSpec {
            program: "node".to_string(),
            args: vec![sidecar_str, "card-render".to_string()],
            timeout: CARD_RENDER_TIMEOUT,
        },
        font_dir: dev_fonts,
        using_bundled_runtime: false,
    }
}

fn locate_dev_sidecar_entry() -> PathBuf {
    let direct = PathBuf::from(DEFAULT_DEV_SIDECAR_REL);
    if direct.is_file() {
        return direct;
    }

    if let Ok(cwd) = std::env::current_dir() {
        let mut cursor: Option<&Path> = Some(cwd.as_path());
        for _ in 0..4 {
            if let Some(dir) = cursor {
                let candidate = dir.join(DEFAULT_DEV_SIDECAR_REL);
                if candidate.is_file() {
                    return candidate;
                }
                cursor = dir.parent();
            } else {
                break;
            }
        }
    }

    direct
}

fn has_env_non_empty(key: &str) -> bool {
    std::env::var(key)
        .ok()
        .is_some_and(|v| !v.trim().is_empty())
}

pub struct DesktopRuntime {
    api_base_url: String,
    session_token: String,
    media_token: String,
    pub orchestrator: Orchestrator,
    pub shutdown: ShutdownCoordinator,
    pub data_dir: PathBuf,
    pub sidecar_runtime: ResolvedSidecarRuntime,
    scheduler_stop: Arc<Notify>,
    server_shutdown_tx: Mutex<Option<oneshot::Sender<()>>>,
    server_task: Mutex<Option<JoinHandle<()>>>,
    scheduler_task: Mutex<Option<JoinHandle<()>>>,
}

impl DesktopRuntime {
    pub async fn start(config: DesktopRuntimeConfig) -> Result<Self, CoreError> {
        let keyring: Arc<dyn KeyringStore> = Arc::new(WindowsCredentialKeyring::new());
        Self::start_with_keyring(config, keyring).await
    }

    pub async fn start_with_keyring(
        config: DesktopRuntimeConfig,
        keyring: Arc<dyn KeyringStore>,
    ) -> Result<Self, CoreError> {
        std::fs::create_dir_all(&config.data_dir)?;
        let db_path = config.data_dir.join("account_control.db");

        let sidecar_runtime = resolve_sidecar_commands(config.resource_dir.as_deref());
        if sidecar_runtime.using_bundled_runtime {
            if let Some(ref font_dir) = sidecar_runtime.font_dir {
                if !has_env_non_empty("CARD_RENDERER_FONT_DIR") {
                    std::env::set_var("CARD_RENDERER_FONT_DIR", font_dir);
                }
            }
        }

        let (store, vault_result) = bootstrap_store_with_keyring(&db_path, keyring.as_ref())?;
        let ai_router = AiRouter::with_store(AiEnvOverrides::from_env(), store.clone())?;
        let shutdown = ShutdownCoordinator::new();

        let browser_runner = if !sidecar_runtime.using_bundled_runtime
            && (has_env_non_empty("XHS_BROWSER_RUNNER_CMD")
                || has_env_non_empty("ACCOUNT_CONTROL_SIDECAR_CMD"))
        {
            SubprocessBrowserRunner::from_env()?.with_shutdown(shutdown.clone())
        } else {
            SubprocessBrowserRunner::new(sidecar_runtime.browser_spec.clone())
                .with_shutdown(shutdown.clone())
        };

        let card_renderer = if !sidecar_runtime.using_bundled_runtime
            && (has_env_non_empty("CARD_RENDERER_CMD")
                || has_env_non_empty("ACCOUNT_CONTROL_SIDECAR_CMD"))
        {
            SubprocessCardRenderer::from_env()?.with_shutdown(shutdown.clone())
        } else {
            SubprocessCardRenderer::new(sidecar_runtime.card_renderer_spec.clone())
                .with_shutdown(shutdown.clone())
        };

        let orch_config = OrchestratorConfig::from_env(&config.data_dir);
        let orchestrator = Orchestrator::new(
            store,
            ai_router,
            Arc::new(browser_runner),
            Arc::new(card_renderer),
            Arc::new(SystemClock),
            orch_config,
        )
        .with_keyring(keyring)
        .with_shutdown(shutdown.clone());

        match vault_result {
            BootstrapVaultResult::Ready(_) => {
                let recovered = orchestrator.startup_recover()?;
                if recovered > 0 {
                    info!(recovered, "recovered interrupted deliveries on desktop startup");
                }
            }
            BootstrapVaultResult::RecoveryRequired { reason } => {
                warn!(
                    reason = %reason,
                    "desktop vault started in credential_reset_required recovery mode"
                );
            }
        }

        let auth = AuthConfig::generate_ephemeral();
        let session_token = auth
            .session_token()
            .ok_or_else(|| CoreError::Config("ephemeral session token missing".to_string()))?
            .to_string();
        let media_token = auth
            .media_token()
            .ok_or_else(|| CoreError::Config("ephemeral media token missing".to_string()))?
            .to_string();

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .map_err(|e| CoreError::Config(format!("failed to bind loopback HTTP server: {e}")))?;
        let local_addr = listener.local_addr().map_err(|e| {
            CoreError::Config(format!("failed to read bound loopback socket address: {e}"))
        })?;
        let api_base_url = format!("http://{local_addr}/api/v1");

        let router = build_router_with_auth(orchestrator.clone(), auth);
        let (server_shutdown_tx, server_shutdown_rx) = oneshot::channel::<()>();

        let server_task = tokio::spawn(async move {
            let result = axum::serve(listener, router)
                .with_graceful_shutdown(async move {
                    let _ = server_shutdown_rx.await;
                })
                .await;
            if let Err(err) = result {
                error!(%err, "embedded desktop loopback server terminated with error");
            }
        });

        let scheduler_stop = Arc::new(Notify::new());
        let bg_orch = orchestrator.clone();
        let bg_shutdown = shutdown.clone();
        let bg_stop = Arc::clone(&scheduler_stop);
        let tick_interval = config.scheduler_tick_interval.max(Duration::from_secs(1));

        let scheduler_task = tokio::spawn(async move {
            let mut interval = tokio::time::interval(tick_interval);
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                tokio::select! {
                    _ = bg_stop.notified() => break,
                    _ = interval.tick() => {
                        if bg_shutdown.is_shutting_down() {
                            break;
                        }
                        if bg_orch.store.is_recovery_required() {
                            continue;
                        }
                        if let Err(err) = bg_orch.scheduler_tick().await {
                            error!(%err, "background desktop scheduler tick failed");
                        }
                    }
                }
            }
        });

        info!(
            api_base_url = %api_base_url,
            db = %db_path.display(),
            bundled_runtime = sidecar_runtime.using_bundled_runtime,
            recovery_required = orchestrator.store.is_recovery_required(),
            "embedded desktop runtime started"
        );

        Ok(Self {
            api_base_url,
            session_token,
            media_token,
            orchestrator,
            shutdown,
            data_dir: config.data_dir,
            sidecar_runtime,
            scheduler_stop,
            server_shutdown_tx: Mutex::new(Some(server_shutdown_tx)),
            server_task: Mutex::new(Some(server_task)),
            scheduler_task: Mutex::new(Some(scheduler_task)),
        })
    }

    pub fn api_base_url(&self) -> &str {
        &self.api_base_url
    }

    pub fn bootstrap_payload(&self) -> DesktopBootstrapPayload {
        DesktopBootstrapPayload {
            api_base_url: self.api_base_url.clone(),
            session_token: self.session_token.clone(),
            media_token: self.media_token.clone(),
            recovery_required: self.orchestrator.store.is_recovery_required(),
            recovery_reason: self.orchestrator.store.recovery_reason(),
        }
    }

    pub async fn graceful_shutdown(
        &self,
        grace_timeout: Duration,
    ) -> Result<ShutdownReport, CoreError> {
        let report = self
            .shutdown
            .begin_shutdown(&self.orchestrator.store, grace_timeout, Utc::now())
            .await?;

        self.scheduler_stop.notify_waiters();

        if let Some(tx) = self.server_shutdown_tx.lock().await.take() {
            let _ = tx.send(());
        }

        if let Some(handle) = self.scheduler_task.lock().await.take() {
            let _ = tokio::time::timeout(Duration::from_secs(2), handle).await;
        }

        if let Some(handle) = self.server_task.lock().await.take() {
            let _ = tokio::time::timeout(Duration::from_secs(2), handle).await;
        }

        Ok(report)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use account_control_core::keyring::{InMemoryKeyringStore, KeyringStore};
    use reqwest::StatusCode;
    use serde_json::{json, Value};
    use tempfile::TempDir;

    use super::{resolve_sidecar_commands, DesktopRuntime, DesktopRuntimeConfig};

    fn test_config(tmp: &TempDir) -> DesktopRuntimeConfig {
        DesktopRuntimeConfig {
            data_dir: tmp.path().join("data"),
            resource_dir: None,
            scheduler_tick_interval: Duration::from_secs(60),
        }
    }

    #[tokio::test]
    async fn embedded_loopback_enforces_ephemeral_auth_and_split_tokens() {
        let tmp = TempDir::new().expect("create temp dir");
        let keyring: Arc<dyn KeyringStore> = Arc::new(InMemoryKeyringStore::new());

        let runtime = DesktopRuntime::start_with_keyring(test_config(&tmp), keyring)
            .await
            .expect("desktop runtime starts cleanly");

        let bootstrap = runtime.bootstrap_payload();
        assert!(bootstrap.api_base_url.starts_with("http://127.0.0.1:"));
        assert!(
            bootstrap.api_base_url.ends_with("/api/v1"),
            "api_base_url must include /api/v1 prefix expected by console client"
        );
        let origin = bootstrap
            .api_base_url
            .strip_suffix("/api/v1")
            .expect("/api/v1 suffix");
        let port: u16 = origin
            .rsplit(':')
            .next()
            .expect("port segment")
            .parse()
            .expect("valid numeric port");
        assert!(port > 0, "ephemeral port must be non-zero");
        assert!(!bootstrap.session_token.is_empty());
        assert!(!bootstrap.media_token.is_empty());
        assert_ne!(
            bootstrap.session_token, bootstrap.media_token,
            "session_token and media_token must be distinct"
        );
        assert!(!bootstrap.recovery_required);
        assert!(bootstrap.recovery_reason.is_none());

        let client = reqwest::Client::new();
        let health_url = format!("{}/health", bootstrap.api_base_url);

        let unauth_resp = client
            .get(&health_url)
            .send()
            .await
            .expect("unauth health request");
        assert_eq!(unauth_resp.status(), StatusCode::UNAUTHORIZED);

        let wrong_token_resp = client
            .get(&health_url)
            .bearer_auth(&bootstrap.media_token)
            .send()
            .await
            .expect("media token rejected on session route");
        assert_eq!(wrong_token_resp.status(), StatusCode::UNAUTHORIZED);

        let auth_resp = client
            .get(&health_url)
            .bearer_auth(&bootstrap.session_token)
            .send()
            .await
            .expect("authenticated health request");
        assert_eq!(auth_resp.status(), StatusCode::OK);
        let body: Value = auth_resp.json().await.expect("parse health json");
        assert_eq!(body["status"], "ok");
        assert_eq!(body["recovery_required"], false);

        let report = runtime
            .graceful_shutdown(Duration::from_secs(5))
            .await
            .expect("graceful shutdown succeeds");
        assert!(report.drained_cleanly);
        assert!(report.wal_checkpointed);
        assert_eq!(report.remaining_in_flight, 0);
    }

    #[tokio::test]
    async fn key_mismatch_enters_recovery_mode_and_resets_cleanly() {
        let tmp = TempDir::new().expect("create temp dir");

        // First boot writes the vault sentinel with key #1 and shuts down cleanly.
        let initial_keyring: Arc<dyn KeyringStore> = Arc::new(InMemoryKeyringStore::new());
        let first_boot = DesktopRuntime::start_with_keyring(test_config(&tmp), initial_keyring)
            .await
            .expect("initial boot succeeds");
        assert!(!first_boot.bootstrap_payload().recovery_required);
        first_boot
            .graceful_shutdown(Duration::from_secs(5))
            .await
            .expect("first boot shutdown");

        // Second boot simulates missing keyring entry against existing DB sentinel.
        let empty_keyring = Arc::new(InMemoryKeyringStore::new());
        let keyring_dyn: Arc<dyn KeyringStore> = empty_keyring.clone();
        let runtime = DesktopRuntime::start_with_keyring(test_config(&tmp), keyring_dyn)
            .await
            .expect("desktop runtime enters recovery mode without panic");

        let bootstrap = runtime.bootstrap_payload();
        assert!(bootstrap.recovery_required);
        assert!(bootstrap.recovery_reason.is_some());

        let client = reqwest::Client::new();

        // Business routes must return 423 Locked while recovery is required.
        let accounts_resp = client
            .get(format!("{}/accounts", bootstrap.api_base_url))
            .bearer_auth(&bootstrap.session_token)
            .send()
            .await
            .expect("accounts request during recovery");
        assert_eq!(accounts_resp.status(), StatusCode::LOCKED);

        // Reset credentials endpoint must succeed and restore normal operation.
        let reset_resp = client
            .post(format!(
                "{}/system/recovery/reset-credentials",
                bootstrap.api_base_url
            ))
            .bearer_auth(&bootstrap.session_token)
            .json(&json!({ "confirm": true }))
            .send()
            .await
            .expect("reset credentials request");
        assert_eq!(reset_resp.status(), StatusCode::OK);
        let reset_body: Value = reset_resp.json().await.expect("parse reset response");
        assert_eq!(reset_body["ok"], true);

        // Live bootstrap payload reflects recovery cleared immediately.
        let post_reset_bootstrap = runtime.bootstrap_payload();
        assert!(!post_reset_bootstrap.recovery_required);
        assert!(post_reset_bootstrap.recovery_reason.is_none());

        // New key must now be stored in keyring and business routes unlocked.
        assert!(empty_keyring
            .get_master_key()
            .expect("read new keyring key")
            .is_some());
        let unlocked_accounts = client
            .get(format!("{}/accounts", bootstrap.api_base_url))
            .bearer_auth(&bootstrap.session_token)
            .send()
            .await
            .expect("accounts request after reset");
        assert_eq!(unlocked_accounts.status(), StatusCode::OK);

        let report = runtime
            .graceful_shutdown(Duration::from_secs(5))
            .await
            .expect("shutdown after recovery");
        assert!(report.drained_cleanly);
        assert!(report.wal_checkpointed);
    }

    #[tokio::test]
    async fn graceful_shutdown_drains_in_flight_work_and_checkpoints_wal() {
        let tmp = TempDir::new().expect("create temp dir");
        let keyring: Arc<dyn KeyringStore> = Arc::new(InMemoryKeyringStore::new());
        let runtime = DesktopRuntime::start_with_keyring(test_config(&tmp), keyring)
            .await
            .expect("desktop runtime starts cleanly");

        let guard = runtime
            .shutdown
            .try_enter_in_flight()
            .expect("in-flight guard acquired before shutdown");

        let release_task = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(80)).await;
            drop(guard);
        });

        let report = runtime
            .graceful_shutdown(Duration::from_secs(3))
            .await
            .expect("graceful shutdown drains cleanly");
        release_task.await.expect("release task completed");

        assert!(report.drained_cleanly);
        assert_eq!(report.remaining_in_flight, 0);
        assert!(report.wal_checkpointed);
        assert!(runtime.shutdown.is_shutting_down());
        assert!(
            runtime.shutdown.try_enter_in_flight().is_none(),
            "new in-flight work must be rejected once shutdown has begun"
        );

        // Idempotent second shutdown call must succeed without error.
        let second_report = runtime
            .graceful_shutdown(Duration::from_secs(1))
            .await
            .expect("repeated graceful shutdown is idempotent");
        assert!(second_report.drained_cleanly);
        assert!(second_report.wal_checkpointed);
    }

    #[test]
    fn resolve_sidecar_commands_prefers_staged_bundled_runtime() {
        let tmp = TempDir::new().expect("create temp dir");
        let runtime_dir = tmp.path().join("runtime");
        let node_dir = runtime_dir.join("node");
        let sidecar_dir = runtime_dir.join("sidecar");
        let fonts_dir = runtime_dir.join("fonts");

        std::fs::create_dir_all(&node_dir).expect("create node dir");
        std::fs::create_dir_all(&sidecar_dir).expect("create sidecar dir");
        std::fs::create_dir_all(&fonts_dir).expect("create fonts dir");

        let node_bin_name = if cfg!(windows) { "node.exe" } else { "node" };
        let node_path = node_dir.join(node_bin_name);
        let sidecar_path = sidecar_dir.join("sidecar.cjs");
        std::fs::write(&node_path, b"stub-node").expect("write stub node");
        std::fs::write(&sidecar_path, b"console.log('{}');").expect("write stub sidecar");

        let resolved = resolve_sidecar_commands(Some(tmp.path()));
        assert!(resolved.using_bundled_runtime);
        assert_eq!(resolved.browser_spec.program, node_path.to_string_lossy());
        assert_eq!(
            resolved.browser_spec.args,
            vec![sidecar_path.to_string_lossy().into_owned(), "browser".to_string()]
        );
        assert_eq!(
            resolved.card_renderer_spec.program,
            node_path.to_string_lossy()
        );
        assert_eq!(
            resolved.card_renderer_spec.args,
            vec![
                sidecar_path.to_string_lossy().into_owned(),
                "card-render".to_string()
            ]
        );
        assert_eq!(resolved.font_dir, Some(fonts_dir));

        // When resource dir has no staged runtime, cleanly falls back to system node.
        let empty_tmp = TempDir::new().expect("create empty temp dir");
        let fallback = resolve_sidecar_commands(Some(empty_tmp.path()));
        assert!(!fallback.using_bundled_runtime);
        assert_eq!(fallback.browser_spec.program, "node");
        assert_eq!(fallback.card_renderer_spec.program, "node");
        assert_eq!(fallback.browser_spec.args.last().map(String::as_str), Some("browser"));
        assert_eq!(
            fallback.card_renderer_spec.args.last().map(String::as_str),
            Some("card-render")
        );
    }
}
