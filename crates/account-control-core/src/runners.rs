use std::collections::HashMap;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use tokio::io::AsyncWriteExt;
use tokio::process::Command;
use tokio::sync::{Mutex as AsyncMutex, OwnedMutexGuard, Semaphore, SemaphorePermit};

use crate::domain::{
    BrowserRunnerRequest, BrowserRunnerResponse, CardRenderRequest, CardRenderResponse,
    ExecutionBackend,
};
use crate::error::CoreError;
use crate::shutdown::ShutdownCoordinator;

pub const DEFAULT_SIDECAR_CMD: &str = "node web/packages/sidecar/dist/sidecar.cjs";

#[async_trait]
pub trait BrowserRunner: Send + Sync {
    async fn execute(&self, req: BrowserRunnerRequest) -> Result<BrowserRunnerResponse, CoreError>;
}

#[async_trait]
pub trait CardRenderer: Send + Sync {
    async fn render(&self, req: CardRenderRequest) -> Result<CardRenderResponse, CoreError>;
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct ExternalProfile {
    backend: ExecutionBackend,
    id: String,
}

impl ExternalProfile {
    fn from_binding(backend: ExecutionBackend, profile_id: Option<&str>) -> Option<Self> {
        let id = profile_id?.trim();
        (backend.is_external_antidetect() && !id.is_empty()).then(|| Self {
            backend,
            id: id.to_owned(),
        })
    }
}

pub(crate) struct CoordinatedBrowserRunner {
    runner: Arc<dyn BrowserRunner>,
    browser_slots: Semaphore,
    profile_locks: Mutex<HashMap<ExternalProfile, Arc<AsyncMutex<()>>>>,
}

impl CoordinatedBrowserRunner {
    pub(crate) fn new(runner: Arc<dyn BrowserRunner>, max_concurrent: usize) -> Self {
        Self {
            runner,
            browser_slots: Semaphore::new(max_concurrent.max(1)),
            profile_locks: Mutex::new(HashMap::new()),
        }
    }

    fn profile_lock(&self, profile: &ExternalProfile) -> Arc<AsyncMutex<()>> {
        let mut profiles = self
            .profile_locks
            .lock()
            .expect("profile lock map poisoned");
        profiles.retain(|_, lock| Arc::strong_count(lock) > 1);
        profiles.entry(profile.clone()).or_default().clone()
    }

    pub(crate) async fn prepare(
        &self,
        backend: ExecutionBackend,
        external_profile_id: Option<&str>,
    ) -> Result<PreparedBrowserRun<'_>, CoreError> {
        let profile = ExternalProfile::from_binding(backend, external_profile_id);
        let profile_slot = match &profile {
            Some(profile) => Some(self.profile_lock(profile).lock_owned().await),
            None => None,
        };
        let slot = self
            .browser_slots
            .acquire()
            .await
            .map_err(|err| CoreError::Runner(format!("browser semaphore closed: {err}")))?;
        Ok(PreparedBrowserRun {
            runner: self.runner.as_ref(),
            profile,
            _browser_slot: slot,
            _profile_slot: profile_slot,
        })
    }
}

pub(crate) struct PreparedBrowserRun<'a> {
    runner: &'a dyn BrowserRunner,
    profile: Option<ExternalProfile>,
    _browser_slot: SemaphorePermit<'a>,
    _profile_slot: Option<OwnedMutexGuard<()>>,
}

impl PreparedBrowserRun<'_> {
    pub(crate) async fn execute(
        self,
        req: BrowserRunnerRequest,
    ) -> Result<BrowserRunnerResponse, CoreError> {
        let profile = ExternalProfile::from_binding(
            req.execution_backend,
            req.external_profile_id.as_deref(),
        );
        if self.profile != profile {
            return Err(CoreError::Conflict(
                "排队期间外部浏览器环境已变更".to_string(),
            ));
        }
        self.runner.execute(req).await
    }
}

#[derive(Debug, Clone)]
pub struct CommandSpec {
    pub program: String,
    pub args: Vec<String>,
    pub timeout: Duration,
}

impl CommandSpec {
    pub fn parse_command_line(cmdline: &str, timeout: Duration) -> Result<Self, CoreError> {
        let parts: Vec<String> = cmdline
            .split_whitespace()
            .map(ToString::to_string)
            .collect();
        let (program, args) = parts
            .split_first()
            .ok_or_else(|| CoreError::Config("empty runner command line".to_string()))?;
        Ok(Self {
            program: program.clone(),
            args: args.to_vec(),
            timeout,
        })
    }

    pub fn with_subcommand(mut self, subcommand: &str) -> Self {
        self.args.push(subcommand.to_string());
        self
    }
}

struct ChildPidGuard {
    shutdown: Option<ShutdownCoordinator>,
    pid: Option<u32>,
}

impl Drop for ChildPidGuard {
    fn drop(&mut self) {
        if let (Some(ref coord), Some(pid)) = (&self.shutdown, self.pid) {
            coord.unregister_child_pid(pid);
        }
    }
}

async fn run_json_subprocess<Req: serde::Serialize, Resp: serde::de::DeserializeOwned>(
    spec: &CommandSpec,
    label: &str,
    req: &Req,
    shutdown: Option<&ShutdownCoordinator>,
) -> Result<Resp, CoreError> {
    let input_json = serde_json::to_vec(req)?;

    let mut child = Command::new(&spec.program)
        .args(&spec.args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| {
            CoreError::Runner(format!(
                "failed to spawn {label} ('{}'): {e}",
                spec.program
            ))
        })?;

    let pid = child.id();
    if let (Some(coord), Some(p)) = (shutdown, pid) {
        coord.register_child_pid(p);
    }
    let _pid_guard = ChildPidGuard {
        shutdown: shutdown.cloned(),
        pid,
    };

    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(&input_json)
            .await
            .map_err(|e| CoreError::Runner(format!("failed to write stdin to {label}: {e}")))?;
        stdin
            .shutdown()
            .await
            .map_err(|e| CoreError::Runner(format!("failed to close stdin to {label}: {e}")))?;
    }

    let output = tokio::time::timeout(spec.timeout, child.wait_with_output())
        .await
        .map_err(|_| {
            CoreError::Runner(format!(
                "{label} timed out after {}s",
                spec.timeout.as_secs()
            ))
        })?
        .map_err(|e| CoreError::Runner(format!("{label} execution error: {e}")))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        return Err(CoreError::Runner(format!(
            "{label} exited with status {:?}; stderr='{}'; stdout='{}'",
            output.status.code(),
            stderr.trim(),
            stdout.trim()
        )));
    }

    let stdout_str = String::from_utf8_lossy(&output.stdout);
    let trimmed = stdout_str.trim();
    if trimmed.is_empty() {
        return Err(CoreError::Runner(format!(
            "{label} returned empty stdout (stderr='{}')",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }

    serde_json::from_str(trimmed).map_err(|e| {
        CoreError::Runner(format!(
            "{label} returned invalid JSON: {e}; raw='{trimmed}'"
        ))
    })
}

#[derive(Clone)]
pub struct SubprocessBrowserRunner {
    spec: CommandSpec,
    shutdown: Option<ShutdownCoordinator>,
}

impl SubprocessBrowserRunner {
    pub fn new(spec: CommandSpec) -> Self {
        Self {
            spec,
            shutdown: None,
        }
    }

    pub fn with_shutdown(mut self, shutdown: ShutdownCoordinator) -> Self {
        self.shutdown = Some(shutdown);
        self
    }

    pub fn default_command() -> Self {
        Self {
            spec: CommandSpec::parse_command_line(DEFAULT_SIDECAR_CMD, Duration::from_secs(180))
                .expect("static sidecar command parses")
                .with_subcommand("browser"),
            shutdown: None,
        }
    }

    pub fn from_env() -> Result<Self, CoreError> {
        if let Ok(cmd) = std::env::var("XHS_BROWSER_RUNNER_CMD") {
            if !cmd.trim().is_empty() {
                return Ok(Self::new(CommandSpec::parse_command_line(
                    &cmd,
                    Duration::from_secs(180),
                )?));
            }
        }
        if let Ok(sidecar_cmd) = std::env::var("ACCOUNT_CONTROL_SIDECAR_CMD") {
            if !sidecar_cmd.trim().is_empty() {
                return Ok(Self::new(
                    CommandSpec::parse_command_line(&sidecar_cmd, Duration::from_secs(180))?
                        .with_subcommand("browser"),
                ));
            }
        }
        Ok(Self::default_command())
    }
}

#[async_trait]
impl BrowserRunner for SubprocessBrowserRunner {
    async fn execute(&self, req: BrowserRunnerRequest) -> Result<BrowserRunnerResponse, CoreError> {
        run_json_subprocess(&self.spec, "sidecar-browser", &req, self.shutdown.as_ref()).await
    }
}

#[derive(Clone)]
pub struct SubprocessCardRenderer {
    spec: CommandSpec,
    shutdown: Option<ShutdownCoordinator>,
}

impl SubprocessCardRenderer {
    pub fn new(spec: CommandSpec) -> Self {
        Self {
            spec,
            shutdown: None,
        }
    }

    pub fn with_shutdown(mut self, shutdown: ShutdownCoordinator) -> Self {
        self.shutdown = Some(shutdown);
        self
    }

    pub fn default_command() -> Self {
        Self {
            spec: CommandSpec::parse_command_line(DEFAULT_SIDECAR_CMD, Duration::from_secs(60))
                .expect("static sidecar command parses")
                .with_subcommand("card-render"),
            shutdown: None,
        }
    }

    pub fn from_env() -> Result<Self, CoreError> {
        if let Ok(cmd) = std::env::var("CARD_RENDERER_CMD") {
            if !cmd.trim().is_empty() {
                return Ok(Self::new(CommandSpec::parse_command_line(
                    &cmd,
                    Duration::from_secs(60),
                )?));
            }
        }
        if let Ok(sidecar_cmd) = std::env::var("ACCOUNT_CONTROL_SIDECAR_CMD") {
            if !sidecar_cmd.trim().is_empty() {
                return Ok(Self::new(
                    CommandSpec::parse_command_line(&sidecar_cmd, Duration::from_secs(60))?
                        .with_subcommand("card-render"),
                ));
            }
        }
        Ok(Self::default_command())
    }
}

#[async_trait]
impl CardRenderer for SubprocessCardRenderer {
    async fn render(&self, req: CardRenderRequest) -> Result<CardRenderResponse, CoreError> {
        run_json_subprocess(
            &self.spec,
            "sidecar-card-render",
            &req,
            self.shutdown.as_ref(),
        )
        .await
    }
}
