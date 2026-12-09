use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use account_control_core::ai_router::{AiRouter, AiRouterConfig};
use account_control_core::api::build_router;
use account_control_core::clock::SystemClock;
use account_control_core::orchestrator::{Orchestrator, OrchestratorConfig};
use account_control_core::runners::{
    CommandSpec, SubprocessBrowserRunner, SubprocessCardRenderer,
};
use account_control_core::store::Store;
use account_control_core::vault::SecretVault;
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
    let vault = match SecretVault::from_env() {
        Ok(v) => v,
        Err(err) => {
            eprintln!("FATAL: {err}");
            std::process::exit(1);
        }
    };

    let data_dir = PathBuf::from(
        std::env::var("ACCOUNT_CONTROL_DATA_DIR").unwrap_or_else(|_| "./data".to_string()),
    );
    let db_path = data_dir.join("account_control.db");
    let store = Store::open(&db_path, vault).expect("failed to open SQLite WAL database");

    let ai_router =
        AiRouter::new(AiRouterConfig::from_env()).expect("failed to initialize AI router");

    let browser_runner = match std::env::var("XHS_BROWSER_RUNNER_CMD") {
        Ok(cmd) if !cmd.trim().is_empty() => SubprocessBrowserRunner::new(
            CommandSpec::parse_command_line(&cmd, Duration::from_secs(180))
                .expect("invalid XHS_BROWSER_RUNNER_CMD"),
        ),
        _ => SubprocessBrowserRunner::default_command(),
    };

    let card_renderer = match std::env::var("CARD_RENDERER_CMD") {
        Ok(cmd) if !cmd.trim().is_empty() => SubprocessCardRenderer::new(
            CommandSpec::parse_command_line(&cmd, Duration::from_secs(60))
                .expect("invalid CARD_RENDERER_CMD"),
        ),
        _ => SubprocessCardRenderer::default_command(),
    };

    let orch_config = OrchestratorConfig::from_env(&data_dir);
    let orchestrator = Orchestrator::new(
        store,
        ai_router,
        Arc::new(browser_runner),
        Arc::new(card_renderer),
        Arc::new(SystemClock),
        orch_config,
    );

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
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(tick_secs.max(1)));
        loop {
            interval.tick().await;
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
    axum::serve(listener, app).await.expect("server exited with error");
}
