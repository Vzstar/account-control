use std::process::Stdio;
use std::time::Duration;

use async_trait::async_trait;
use tokio::io::AsyncWriteExt;
use tokio::process::Command;

use crate::domain::{
    BrowserRunnerRequest, BrowserRunnerResponse, CardRenderRequest, CardRenderResponse,
};
use crate::error::CoreError;

#[async_trait]
pub trait BrowserRunner: Send + Sync {
    async fn execute(&self, req: BrowserRunnerRequest) -> Result<BrowserRunnerResponse, CoreError>;
}

#[async_trait]
pub trait CardRenderer: Send + Sync {
    async fn render(&self, req: CardRenderRequest) -> Result<CardRenderResponse, CoreError>;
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
}

async fn run_json_subprocess<Req: serde::Serialize, Resp: serde::de::DeserializeOwned>(
    spec: &CommandSpec,
    label: &str,
    req: &Req,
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

#[derive(Debug, Clone)]
pub struct SubprocessBrowserRunner {
    spec: CommandSpec,
}

impl SubprocessBrowserRunner {
    pub fn new(spec: CommandSpec) -> Self {
        Self { spec }
    }

    pub fn default_command() -> Self {
        Self {
            spec: CommandSpec::parse_command_line(
                "uv run --directory runners/xhs-browser xhs-browser-runner",
                Duration::from_secs(180),
            )
            .expect("static command parses"),
        }
    }
}

#[async_trait]
impl BrowserRunner for SubprocessBrowserRunner {
    async fn execute(&self, req: BrowserRunnerRequest) -> Result<BrowserRunnerResponse, CoreError> {
        run_json_subprocess(&self.spec, "xhs-browser-runner", &req).await
    }
}

#[derive(Debug, Clone)]
pub struct SubprocessCardRenderer {
    spec: CommandSpec,
}

impl SubprocessCardRenderer {
    pub fn new(spec: CommandSpec) -> Self {
        Self { spec }
    }

    pub fn default_command() -> Self {
        Self {
            spec: CommandSpec::parse_command_line(
                "node web/packages/card-renderer/dist/cli.js",
                Duration::from_secs(60),
            )
            .expect("static command parses"),
        }
    }
}

#[async_trait]
impl CardRenderer for SubprocessCardRenderer {
    async fn render(&self, req: CardRenderRequest) -> Result<CardRenderResponse, CoreError> {
        run_json_subprocess(&self.spec, "card-renderer", &req).await
    }
}
