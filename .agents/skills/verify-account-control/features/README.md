# Account Control verification map

This directory is the maintained source for verifying the user-facing behavior of Account Control. Read this index before driving the app, then follow the matching feature recipe.

## Baseline preconditions

- Launch an isolated instance with `node .agents/skills/verify-account-control/scripts/verify-ctl.mjs launch --run-id <id>`.
- Run `node .agents/skills/verify-account-control/scripts/verify-ctl.mjs doctor --state "<state_path>"` and require `"ok": true`, an isolated temp `data_dir`, `recovery_required: false`, and active signed AdapterPack `1.0.0`.
- Never drive the user's installed Windows Tauri desktop app (`D:\soft\AccountControl` / `%APPDATA%\com.accountcontrol.desktop`) or running Docker Compose stack (`8787` / `8080`).
- Local Chrome or Edge must be installed for real Playwright browser driving and `EnvironmentPreflight`.

## Driving conventions

- Start every recipe from the clean baseline state unless its `Preconditions:` list a prior setup step.
- Prefer ARIA roles (`button`, `textbox`, `combobox`), explicit `<label>` associations, and visible Simplified Chinese labels over CSS classes or DOM coordinates.
- Treat quoted Chinese button names, form labels, and flag names literally.
- Run UI journeys through `verify-ctl.mjs browser` and read-only persistence checks through `verify-ctl.mjs api` or `api_assert`.
- Always run `verify-ctl.mjs cleanup --state "<state_path>"` after each run and verify `evidence_survives: true`.

## Proof and skip reporting

- Capture both the user action and the resulting persisted state, not only the final screen.
- UI proof includes a full-page screenshot (`*.png`), an ARIA snapshot (`*.aria.txt`), `proof.json` with zero console/HTTP 4xx-5xx errors, and a copy of `server.log`.
- Mutation proof includes a reload or read-only `/api/v1/*` check confirming SQLite persistence.
- Record the `feature_id` and `entry_point` with every run.
- Report any unreachable external path (for example, live Xiaohongshu QR scan login without a test phone) with the exact unmet precondition. Never report a skipped path as verified.

## Feature entry contract

Each feature file starts with an H1 title and one paragraph describing the user-visible behavior, followed by exactly four H2 sections in this order:

1. `Sub-features` lists short IDs with one line for each behavior.
2. `How to get to it (user POV)` lists every user entry point.
3. `Driving it with verify-ctl` starts with `Preconditions:` and pairs each user action with an exact handle/command and observable result.
4. `Gotchas` lists traps that can waste or invalidate a verification run.

## Features

- [System settings, BYOK AI, and AdapterPack](./settings-byok-and-adapter-pack.md) covers Simple/Advanced BYOK AI setup, connectivity testing, encrypted secret persistence, and signed AdapterPack status.
- [Accounts, isolation, and EnvironmentPreflight](./accounts-isolation-and-preflight.md) covers persona creation, multi-backend account registration (`dev_direct`, exclusive proxy, AdsPower/BitBrowser), and real sidecar two-tier preflight.
- [Brief studio, canonical review, and variant dispatch](./brief-canonical-and-variant-dispatch.md) covers structured brief submission, optional canonical pause/edit/approve, automatic local n-gram embedding fallback on `/embeddings` 404, and 3:4 card rendering.
- [Human review gate and inline card rerender](./review-gate-and-card-rerender.md) covers 1080x1440 card preview, compliance/dedup badges, inline copy editing with re-rendering, and approving into the staggered draft queue.
- [Draft deliveries, reconciliation, rules, and audit](./deliveries-reconciliation-and-audit.md) covers draft-only delivery tracking, manual reconciliation controls, local prohibited-word rules, and audit log filtering.
