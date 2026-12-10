# Draft deliveries, reconciliation, rules, and audit

Deliveries and audit lets an operator monitor idempotent draft-only Xiaohongshu deliveries, inspect or trigger manual reconciliation on ambiguous deliveries, manage local prohibited-word compliance rules, and filter full-chain audit logs.

## Sub-features

- `deliveries-list` shows queued, submitting, ambiguous, and delivered draft jobs with the draft-only safety notice (`绝不自动公开发布`).
- `deliveries-reconcile` opens the reconciliation panel for a delivery to re-probe remote drafts or record manual resolution.
- `compliance-rules-manage` adds or toggles local prohibited keyword/regex rules stored in SQLite.
- `audit-events-filter` lists chronological audit events (account creation, preflight, settings updates, brief dispatch, approvals) and filters them by query string.

## How to get to it (user POV)

- Click `交付与审计` in the left navigation rail.
- Switch among the sub-tabs `草稿交付`, `合规规则` (compliance rules), and `审计日志` (audit events).

## Driving it with verify-ctl

Preconditions:

- `verify-ctl.mjs doctor --state "<state_path>"` reports `"ok": true`.
- Prior recipes or baseline operations have generated at least one audit event (and optionally one draft delivery).

- **Open deliveries and audit.** Click `交付与审计` (`role: "button", name: "交付与审计"`). Confirm the draft-only banner `第一阶段严格止步于小红书草稿箱，绝不自动公开发布。` is visible.
- **Add and persist a compliance rule.** Switch to `违禁词规则` (`role: "button", name: "违禁词规则"`), fill `#r-pat` (`label: "违禁词或正则表达式"`) with `绝对第一测试词`, fill `#r-cat` (`label: "规则分类"`) with `verification`, click `加入待保存列表` (`role: "button", name: "加入待保存列表"`), and then click `保存规则集` (`role: "button", name: "保存规则集"`). Confirm `绝对第一测试词` appears in the rules table and persists.
- **Inspect audit log.** Switch to the audit log sub-tab, type a keyword into the filter box (`placeholder: "按事件类型、账号 ID 或日志摘要筛选..."`), and confirm matching events render in reverse chronological order.
- **Confirm persistence.** Run `api_assert` on `/api/v1/compliance-rules` asserting `expected_status: 200` and `contains_text: "绝对第一测试词"`, and `api_assert` on `/api/v1/audit-events` asserting `expected_status: 200`.
- **Proof.** Capture `screenshot` (`deliveries-audit.png`), `aria_snapshot` (`deliveries-audit.aria.txt`), `api-compliance-rules.json`, and `server.log`.

## Gotchas

- A stored preflight failure queues the affected delivery until a fresh check passes and leaves browser slots available to other accounts. A transient preflight error defers the delivery for 30 seconds before its next submit attempt.
- The database lease bounds preflight, waiting for a browser, and uploading. The safety margin is the smaller of five seconds and half the lease duration. A submit timeout sends the delivery to `ambiguous` for reconciliation.
- Never attempt live remote draft submission against a personal or production Xiaohongshu account; live delivery verification requires a dedicated throwaway test account and stops strictly at the Xiaohongshu draft box.
- `人工对账` only applies to deliveries in states eligible for reconciliation (such as `ambiguous` or `needs_manual_reconciliation`); a fresh run with no ambiguous deliveries will not show an active reconciliation row unless seeded via delivery execution.
- If the attempt changes while a probe or manual decision is pending, the API returns HTTP 409. Reload the delivery before deciding what to do. The [Rust API regressions](../../../../crates/account-control-core/tests/e2e_api/reconcile_generation.rs) exercise this race with a paused local runner.
