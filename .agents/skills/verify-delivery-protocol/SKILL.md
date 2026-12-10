---
name: verify-delivery-protocol
description: >-
  Formal explicit-state BFS model checker for Account Control's DraftDelivery idempotent delivery,
  crash-recovery, lease-expiry, quarantine isolation, and remote reconciliation protocol
  (crates/account-control-core). Use before or after modifying DraftDeliveryStatus transitions,
  scheduler_tick, execute_leased_delivery, reconcile_delivery_via_probe, manual_reconcile_delivery,
  recover_interrupted_deliveries, acquire_due_delivery_leases, transition_delivery, or
  ShutdownCoordinator::begin_shutdown.
---

# Verify Delivery Protocol

Formally explores every reachable interleaving of scheduler ticks, lease expiry, process crashes, graceful shutdown, quarantine transitions, concurrent workers, and remote reconciliation for `DraftDelivery` in `crates/account-control-core`.

## Coverage & Sync Record

- **Last confirmed sync commit:** `56ba02d465128a6212c7c4e96601bc60f3638367`
- **Covered files and functions:**
  - `crates/account-control-core/src/domain.rs`: `DraftDeliveryStatus::transition_to`
  - `crates/account-control-core/src/store.rs`: `recover_interrupted_deliveries`, `acquire_due_delivery_leases_fenced`, `transition_delivery_fenced`
  - `crates/account-control-core/src/orchestrator.rs`: `startup_recover`, `scheduler_tick`, `execute_leased_delivery`, `reconcile_delivery_via_probe`, `manual_reconcile_delivery`
  - `crates/account-control-core/src/runners.rs`: `run_json_subprocess` (`.kill_on_drop(true)`)
  - `crates/account-control-core/src/shutdown.rs`: `ShutdownCoordinator::begin_shutdown`

Before trusting a result, check whether any covered file changed since the sync commit:

```powershell
git diff --stat 56ba02d465128a6212c7c4e96601bc60f3638367 -- `
  crates/account-control-core/src/domain.rs `
  crates/account-control-core/src/store.rs `
  crates/account-control-core/src/orchestrator.rs `
  crates/account-control-core/src/runners.rs `
  crates/account-control-core/src/shutdown.rs
```

Move the **Last confirmed sync commit** above forward **only** after verifying that `scripts/model_check.py` still accurately reflects the code's indivisible steps, SQL transaction boundaries, and error branches at the new commit.

## Properties Verified

1. **`QuarantinedAccountNeverLeased`**
   - **Promise:** A quarantined account is never leased a new draft delivery by `acquire_due_delivery_leases`.
   - **Harm:** Automating a risk-flagged or captcha-blocked account triggers platform suspension.
2. **`CrashDuringSubmittingRecoversToAmbiguous`**
   - **Promise:** Any process crash or graceful shutdown interrupting a `Submitting` delivery transitions it to `Ambiguous`, never directly to `Scheduled`.
   - **Harm:** Rescheduling an interrupted submit without reconciling the remote draft box creates duplicate drafts.
3. **`DeliveredIsTerminal`**
   - **Promise:** Once a delivery reaches `Delivered`, no concurrent `transition_delivery` call can overwrite it back to a non-terminal status.
   - **Harm:** An already-saved remote draft is overwritten back to `Scheduled` or `NeedsManualReconciliation` and can be re-submitted.
4. **`NoUnreconciledRetryAfterSubmitting`**
   - **Promise:** After a submit has created a remote draft, error handling never transitions directly from `Submitting` back to `Scheduled` without reconciliation.
   - **Harm:** Transient network or auth errors after remote save reschedule the job and create duplicate drafts.
5. **`AtMostOnceRemoteDraft`**
   - **Promise:** Under any interleaving of scheduler ticks, lease expiry, crashes, shutdown, and reconciliation, at most one remote draft is ever created per `DraftDelivery`.
   - **Harm:** Duplicate Xiaohongshu drafts are created for the same approved rendition.

## Tool Choice & Scope

- **Tool:** Zero-dependency Python 3 explicit-state BFS model checker ([scripts/model_check.py](./scripts/model_check.py)) that extracts transition guards, SQL transaction/CAS structure, and recovery targets directly from the Rust source files before exploring the full bounded state space (~1,000+ reachable states in `< 20 ms`).
- **Why this tool:** This repo has no JDK/TLA+ toolchain installed, while Python 3 is already mandatory in both local `scripts/verify.ps1` and GitHub Actions CI (`scripts/arch_lint.py`). Reading the Rust guards directly ensures code breakages alter the checked state space immediately.
- **Bounds:** `1` account, `1` delivery, up to `2` concurrent worker tasks (`Worker1`, `Worker2`), `1` concurrent reconciler task, `MAX_ATTEMPTS = 2`.
- **Assumptions & exclusions:**
  - Assumes SQLite `TransactionBehavior::Immediate` serializes single-transaction CAS writes (`acquire_due_delivery_leases_fenced`, `recover_interrupted_deliveries`, `transition_delivery_fenced`); if `transition_delivery` regresses to split read-then-update, the model re-enables read/write interleaving and reports `DeliveredIsTerminal` violations.
  - Assumes the Xiaohongshu sidecar `ReconcileDraft` probe accurately reports `Found` once a remote draft exists and `Absent` before it exists (false-negative remote probes on Xiaohongshu are outside this model).
  - Does not verify AI content generation, card rendering, AEAD vault cryptography, HTTP Bearer auth, or multi-account hourly quota arithmetic.

## How to Run

Check all 5 invariants (exits `0` if all pass, `1` if any invariant has a counterexample):

```powershell
python .agents/skills/verify-delivery-protocol/scripts/model_check.py
```

Check a single invariant (useful when guarding a passing property or verifying a targeted fix):

```powershell
python .agents/skills/verify-delivery-protocol/scripts/model_check.py --check QuarantinedAccountNeverLeased --check CrashDuringSubmittingRecoversToAmbiguous
```

Emit machine-readable JSON:

```powershell
python .agents/skills/verify-delivery-protocol/scripts/model_check.py --json
```

## Current Verification Status (Sync Commit `56ba02d`)

All 5 invariants **PASS** (`46` reachable states, `104` transitions explored, `< 1 ms`, exit code `0`):

1. **`DeliveredIsTerminal` (PASS):** `store.rs:transition_delivery_fenced` executes read, state-machine validation, fencing check, and `UPDATE ... WHERE id = ? AND status = ? [AND lease_owner = ?]` inside a single `TransactionBehavior::Immediate` SQLite transaction and returns `CoreError::Conflict` on stale concurrent updates.
2. **`NoUnreconciledRetryAfterSubmitting` (PASS):** `(DraftDeliveryStatus::Submitting, DraftDeliveryStatus::Scheduled)` is removed from `domain.rs:DraftDeliveryStatus::transition_to`; all post-submit interruptions (`AuthExpired`, `CaptchaRequired`, `AccountRisk`, `TransientNetwork`, `BrowserUnavailable`, timeouts/crashes) transition `Submitting -> Ambiguous` so remote draft reconciliation always precedes any retry.
3. **`AtMostOnceRemoteDraft` (PASS):** `store.rs:acquire_due_delivery_leases_fenced` mints a per-lease unique `Uuid::new_v4()` fencing token, `orchestrator.rs:execute_leased_delivery` bounds `browser_runner.execute` with `tokio::time::timeout` strictly below `lease_duration_secs` (default `240s`), and `runners.rs` enforces `.kill_on_drop(true)` so lingering child processes are terminated prior to lease expiry.

## Real Bug vs. Modeling Error

When a check fails after your change:
1. Inspect the printed `Extracted Rust Code Facts` first. If a regex extractor failed to recognize refactored Rust syntax (for example, `transition_delivery` was moved to a helper or renamed), that is a **modeling error** — update `extract_code_facts` in [scripts/model_check.py](./scripts/model_check.py) so it reads the real code accurately.
2. Walk every step of the printed `Shortest counterexample` directly in `domain.rs`, `store.rs`, `orchestrator.rs`, and `shutdown.rs`. If each step corresponds to a real reachable execution in the Rust code, it is a **real bug** — fix the Rust code (or report the finding) and never weaken the invariant.
3. Only update the model's transitions when an intentional protocol change alters the real state machine, then confirm the updated model still catches a deliberate broken variant before moving `sync_commit` forward.
