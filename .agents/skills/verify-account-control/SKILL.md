---
name: verify-account-control
description: >-
  End-to-end verification harness for Account Control (Simplified Chinese React operator console,
  embedded Rust core HTTP API, and unified Node/TS Playwright+Resvg sidecar). Use when proving UI
  workflows, BYOK settings, multi-backend EnvironmentPreflight, AI brief-to-variant dispatch with
  offline 3:4 card rendering, or draft-only delivery behavior against a real isolated instance.
---

# Verify Account Control

Drive the real Account Control application — Rust core server (`account-control-server`), Simplified Chinese React console (`web/packages/console/dist`), and unified stateless Node/TS sidecar (`web/packages/sidecar/dist/sidecar.cjs`) — in a fully isolated temporary instance so verification never touches the user's installed Windows Tauri desktop app, Windows Credential Manager (`AccountControl/MasterKey`), or Docker Compose ports (`8787` / `8080`).

Read [features/README.md](./features/README.md) first to pick the exact user journey to verify.

## Surfaces & Isolation Boundaries

- **Primary surface (driven by this skill):** Simplified Chinese React Console served over a dedicated loopback proxy (`http://127.0.0.1:<console_port>`) backed by an isolated `account-control-server` (`http://127.0.0.1:<api_port>/api/v1`) and the real `web/packages/sidecar/dist/sidecar.cjs` binary.
- **Secondary surfaces:**
  - **Rust HTTP API (`/api/v1/*`):** Verified alongside UI mutations as a read-only second view via `verify-ctl.mjs api`.
  - **Unified Sidecar CLI (`node web/packages/sidecar/dist/sidecar.cjs <browser|card-render>`):** Invoked naturally by the Rust backend during `EnvironmentPreflight` and 3:4 card rendering.
  - **Windows Tauri Desktop Shell (`crates/account-control-desktop`):** Uses Windows Credential Manager (`AccountControl/MasterKey`) and `%APPDATA%\com.accountcontrol.desktop\data`. **Never** drive the user's installed desktop instance or mutate Windows Credential Manager during automated verification. Verify desktop-shell-only invariants (Tauri IPC bootstrap, `resources/runtime` + `\\?\` stripping, tray shutdown, `<data_dir>/logs/desktop.log`) via `cargo test -p account-control-desktop`.
- **Concurrency:** Multiple verification runs can run side by side safely. Every `launch` allocates ephemeral `127.0.0.1:0` ports, an isolated `%TEMP%/ac-verify-<run_id>/data` SQLite WAL database, and a fresh random 32-byte `ACCOUNT_CONTROL_MASTER_KEY`.

## Launch

Start a clean, isolated instance from an empty data directory (auto-builds `account-control-server`, `console/dist`, and `sidecar.cjs` if missing, runs SQLite WAL migrations, verifies signed AdapterPack `v1.0.0`, and optionally starts a local OpenAI-compatible mock AI server at the production HTTP boundary):

```powershell
node .agents/skills/verify-account-control/scripts/verify-ctl.mjs launch --run-id smoke-01
```

Options:
- `--run-id <id>`: Deterministic run identifier (defaults to timestamp + random hex).
- `--evidence-dir <dir>`: Where proof artifacts are saved (defaults to `%TEMP%/ac-verify-evidence/<run_id>`). **Survives `cleanup`.**
- `--mock-embedding <404|ok>`: Controls the local mock AI `/v1/embeddings` endpoint (default `404`, exercising automatic 4096-dim local char n-gram fallback).
- `--no-mock-ai`: Omit the mock AI server when verifying against a real OpenAI-compatible provider.

Ready criteria enforced by `launch` (exit code `0` and JSON printed to stdout with `state_path`):
1. `GET /api/v1/health` returns HTTP `200` with `{"status":"ok","recovery_required":false}`.
2. `GET /api/v1/adapter-packs` returns HTTP `200` with signed baseline `active_version` (`1.0.0`).
3. `GET <console_url>/` returns HTTP `200` containing `<div id="root">`.

## Doctor

Run this read-only diagnostic before driving any journey or whenever something looks off:

```powershell
node .agents/skills/verify-account-control/scripts/verify-ctl.mjs doctor --state "<state_path>"
```

Confirms:
- Recorded `server`, `proxy`, and (if enabled) `mock_ai` PIDs are alive.
- `data_dir` resides under the OS temp directory (never the repo `./data` or `%APPDATA%`).
- `/api/v1/health` reports `status: "ok"`, `recovery_required: false`, and crate version.
- `/api/v1/adapter-packs` reports an active signed version (`1.0.0`).
- Console root HTML is reachable.

Exits non-zero if any check fails. Never drive an instance that fails `doctor`.

## Drive

Drive the UI with Playwright (`playwright-core` using system Chrome/Edge) via a JSON step recipe, and confirm persisted state with a read-only API query:

```powershell
node .agents/skills/verify-account-control/scripts/verify-ctl.mjs browser `
  --state "<state_path>" `
  --feature "<feature-id>" `
  --entry "<entry-point>" `
  --script "<steps.json>"
```

Supported JSON step actions in `<steps.json>` (string values support `{{CONSOLE_URL}}`, `{{API_BASE_URL}}`, `{{MOCK_AI_BASE_URL}}`, `{{EVIDENCE_DIR}}`):
- `click`, `fill`, `select`, `check`: Target via stable accessible handles (`role` + `name`, `label`, `placeholder`, `text`, or `selector` as last resort).
- `wait_text`: Wait for visible user-facing status/toast/badge text.
- `reload`: Reload the page and wait for `Rust 核心在线` to confirm persistence across reloads.
- `screenshot`: Capture full-page PNG into `<evidence_dir>/<feature-id>/<filename>`.
- `aria_snapshot`: Capture Playwright ARIA tree snapshot into `<evidence_dir>/<feature-id>/<filename>`.
- `api_assert`: Perform a read-only `GET` against `/api/v1/...`, assert `expected_status` and optional `contains_text`, and save the JSON response to `<evidence_dir>/<feature-id>/<filename>`.

Read-only API spot checks:

```powershell
node .agents/skills/verify-account-control/scripts/verify-ctl.mjs api `
  --state "<state_path>" `
  --method GET `
  --path /api/v1/accounts
```

Primary console navigation handles (ARIA `button` names inside `nav[aria-label="主工作区导航"]`):
- `账号与隔离` (`accounts`)
- `选题工作台` (`briefs`)
- `人工审核台` (`review`)
- `交付与审计` (`deliveries`)
- `系统设置` (`settings`)
- Topbar refresh button: `同步状态`

## Evidence

Proof artifacts are written to `<evidence_dir>/<feature-id>/` (outside the disposable `run_dir` so they survive `cleanup`):
- `proof.json`: Feature ID, entry point, console URL, step execution log, `console_errors` (must be `[]`), and `failed_api_responses` (must be `[]`).
- `*.png`: Full-page screenshots showing the console identity (`账号矩阵控制台` + `Rust 核心在线`), the user action, and the resulting state.
- `*.aria.txt`: ARIA accessibility snapshots of the rendered state.
- `*.json`: Read-only API verification dumps confirming persisted database rows (or masked secrets without plaintext leakage).
- `server.log`: Snapshot of `account-control-server` stdout/stderr captured from the isolated run.

Proof standards:
- Drive real UI controls, never test-only endpoints or internal state setters.
- Verify persistence across a page `reload` or via a second read-only API view.
- Never claim real Xiaohongshu QR login or live draft-box upload is verified when using a local test account without an authenticated Xiaohongshu session; report skipped external steps explicitly.
- Draft-only policy: Account Control strictly stops at Xiaohongshu draft-box storage and never auto-publishes.

## Cleanup

Tear down only the PIDs recorded in `instance.json` and remove the disposable `run_dir` (never kill processes by name, and never delete `evidence_dir`):

```powershell
node .agents/skills/verify-account-control/scripts/verify-ctl.mjs cleanup --state "<state_path>"
```

Always run `cleanup` after both passing and failed verification attempts, then verify `evidence_survives: true` in the JSON output and inspect the saved artifacts in `evidence_dir`.

## Helpers

- [scripts/verify-ctl.mjs](./scripts/verify-ctl.mjs) — Cross-platform Node.js lifecycle, doctor, API, Playwright browser driver, and cleanup CLI. Invocations are documented verbatim in `Launch`, `Doctor`, `Drive`, and `Cleanup` above.
- [features/README.md](./features/README.md) — Maintained feature verification map and per-feature recipes.
