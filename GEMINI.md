# Account Control

Multi-account Xiaohongshu content production and draft-first delivery system (Rust core + Tauri v2 Windows desktop shell + unified Node/TS sidecar + Simplified Chinese React console).

## Verify
- Run full gate: `powershell -ExecutionPolicy Bypass -File scripts/verify.ps1` (prepends `.cargo\bin` and WinLibs `mingw64\bin`, then runs `python scripts/arch_lint.py`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, and `pnpm --dir web build && pnpm --dir web typecheck && pnpm --dir web test`).
- Formal delivery protocol check (5/5 invariants): `python .agents/skills/verify-delivery-protocol/scripts/model_check.py` (see `.agents/skills/verify-delivery-protocol/SKILL.md`).
- Isolated Playwright E2E console harness: `.agents/skills/verify-account-control/SKILL.md` (`scripts/verify-ctl.mjs`).
- Stage Windows desktop runtime resources (`node.exe`, `sidecar.cjs`, native modules, offline Noto Sans SC `.otf` fonts) and optionally build the Windows x64 NSIS installer: `powershell -ExecutionPolicy Bypass -File scripts/stage-desktop-resources.ps1 -FontDir <font_dir> -BuildNsis` (Tauri auto-fetches portable NSIS into `%LOCALAPPDATA%\tauri\NSIS` without requiring admin UAC).

## Architecture & Invariants
- `crates/account-control-core` owns all business state, SQLite (`WAL` + `TransactionBehavior::Immediate`), atomic CAS + per-lease UUID fencing token delivery transitions (`acquire_due_delivery_leases_fenced`, `transition_delivery_fenced`), lease-bounded browser execution (`lease_duration_secs` default `240s`, child `.kill_on_drop(true)`), strict `Submitting -> Ambiguous` post-submit recovery (no `Submitting -> Scheduled` bypass), AEAD vault & Windows Credential Manager bootstrap/recovery, ephemeral Bearer/`media_token` auth, split-custody `ExecutionBackend` (`builtin_browser`, `adspower`, `bitbrowser`), two-tier `EnvironmentPreflight`, Ed25519-signed declarative `AdapterPack`, BYOK settings (with automatic 4096-dim local char n-gram fallback on `/embeddings` `404`/`405`/`501` or `400 model_not_found`), `CoreError::into_response` structured `tracing` error logging, and graceful shutdown.
- `crates/account-control-desktop` embeds the Rust core HTTP server on `127.0.0.1:0`, resolves Tauri v2 bundled resources from `<resource_dir>/resources/runtime` while stripping Windows `\\?\` verbatim prefixes (required by Node.js v24), writes runtime logs to `<data_dir>/logs/desktop.log`, exposes `get_desktop_bootstrap` over Tauri IPC, minimizes to the Windows system tray on close, and drains in-flight work on tray exit.
- `web/packages/sidecar` (`dist/sidecar.cjs`) is the single stateless Node/TS sidecar (`card-renderer` + `playwright-core` built-in/CDP browser automation). Legacy `runners/xhs-browser` is permanently retired and forbidden by `scripts/arch_lint.py`.
- Cross-language enums, API route parity, statelessness, zero-`eval` declarative packs, domain vocabulary, desktop resource/verbatim-path resolution, API error logging, embedding fallback, and Docker HTTPS `apt-get` hygiene (no parallel `xargs+curl` bursts or `mirrors.aliyun.com` default) are mechanically enforced by `scripts/arch_lint.py` and `crates/account-control-core/tests/invariants.rs`.
- Delivery remains draft-only (no public auto-publish).

## Current Status (2026-12-10)
- Branch `feat/phase1-5-tauri-desktop-client` (PR #1) includes Phase 1.5, post-install runtime fixes, formal delivery protocol hardening (`56ba02d`), console Rust-regex compliance save fix (`2c4697f`), and project verification skills (`.agents/skills/verify-account-control/` + `.agents/skills/verify-delivery-protocol/`).
- Local verification is green (`scripts/verify.ps1`: 37/37 Rust tests, 27/27 web/sidecar tests; `verify-delivery-protocol`: 5/5 formal invariants PASS; `verify-account-control`: 5/5 E2E features PASS).
- Existing local NSIS installer (`target/release/bundle/nsis/AccountControl_0.1.0_x64-setup.exe`, `55.11 MiB`) and Docker Compose images predate `56ba02d`/`2c4697f` and can be rebuilt if updated local binaries/containers are needed.
