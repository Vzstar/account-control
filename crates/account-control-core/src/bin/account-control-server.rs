use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use account_control_core::ai_router::{AiEnvOverrides, AiRouter};
use account_control_core::api::build_router;
use account_control_core::clock::SystemClock;
use account_control_core::data_dir::DataDirLock;
use account_control_core::keyring::{
    bootstrap_store_with_keyring, BootstrapVaultResult, EnvKeyringStore,
};
use account_control_core::orchestrator::{Orchestrator, OrchestratorConfig};
use account_control_core::runners::{SubprocessBrowserRunner, SubprocessCardRenderer};
use account_control_core::shutdown::ShutdownCoordinator;
use account_control_core::vault::SecretVault;
use chrono::Utc;
use tracing::{error, info};

#[tokio::main]
async fn main() {
    let _ = dotenvy::dotenv();
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "account_control_core=info,account_control_server=info".into()),
        )
        .init();

    // Fail fast if ACCOUNT_CONTROL_MASTER_KEY is missing or invalid (ADR-0005).
    if let Err(err) = SecretVault::from_env() {
        eprintln!("FATAL: {err}");
        std::process::exit(1);
    }

    let data_dir = PathBuf::from(
        std::env::var("ACCOUNT_CONTROL_DATA_DIR").unwrap_or_else(|_| "./data".to_string()),
    );
    let data_dir_lock = DataDirLock::acquire(&data_dir).unwrap_or_else(|err| {
        eprintln!("FATAL: {err}");
        std::process::exit(1);
    });
    let db_path = data_dir.join("account_control.db");
    let (store, vault_state) = bootstrap_store_with_keyring(&db_path, &EnvKeyringStore::new())
        .unwrap_or_else(|err| {
            eprintln!("FATAL: {err}");
            std::process::exit(1);
        });
    if let BootstrapVaultResult::RecoveryRequired { reason } = vault_state {
        eprintln!("FATAL: {reason}");
        std::process::exit(1);
    }
    let store = store.with_data_dir_lock(data_dir_lock);

    let ai_router = AiRouter::with_store(AiEnvOverrides::from_env(), store.clone())
        .expect("failed to initialize AI router");

    let shutdown = ShutdownCoordinator::new();

    let browser_runner = SubprocessBrowserRunner::from_env()
        .expect("invalid browser runner command")
        .with_shutdown(shutdown.clone());

    let card_renderer = SubprocessCardRenderer::from_env()
        .expect("invalid card renderer command")
        .with_shutdown(shutdown.clone());

    let orch_config = OrchestratorConfig::from_env(&data_dir);
    let orchestrator = Orchestrator::new(
        store.clone(),
        ai_router,
        Arc::new(browser_runner),
        Arc::new(card_renderer),
        Arc::new(SystemClock),
        orch_config,
    )
    .with_shutdown(shutdown.clone());

    let recovered = orchestrator
        .startup_recover()
        .expect("startup crash recovery failed");
    if recovered > 0 {
        info!(recovered, "recovered interrupted deliveries on startup");
    }

    let tick_secs: u64 = std::env::var("SCHEDULER_TICK_INTERVAL_SECS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(5);
    let bg_orch = orchestrator.clone();
    let bg_shutdown = shutdown.clone();
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(tick_secs.max(1)));
        loop {
            interval.tick().await;
            if bg_shutdown.is_shutting_down() {
                break;
            }
            if let Err(err) = bg_orch.scheduler_tick().await {
                error!(%err, "background scheduler tick failed");
            }
        }
    });

    let bind_addr: SocketAddr = std::env::var("ACCOUNT_CONTROL_BIND")
        .unwrap_or_else(|_| "127.0.0.1:8787".to_string())
        .parse()
        .expect("invalid ACCOUNT_CONTROL_BIND address");

    let app = build_router(orchestrator);
    let listener = tokio::net::TcpListener::bind(bind_addr)
        .await
        .expect("failed to bind TCP listener");
    info!(%bind_addr, db = %db_path.display(), "account-control-server listening");

    let graceful_shutdown = shutdown.clone();
    let shutdown_store = store.clone();
    axum::serve(listener, app)
        .with_graceful_shutdown(async move {
            let _ = tokio::signal::ctrl_c().await;
            info!("received Ctrl-C; starting graceful shutdown");
            match graceful_shutdown
                .begin_shutdown(&shutdown_store, Duration::from_secs(15), Utc::now())
                .await
            {
                Ok(report) => info!(?report, "graceful shutdown complete"),
                Err(err) => error!(%err, "graceful shutdown encountered error"),
            }
        })
        .await
        .expect("server exited with error");
}
