---
name: verify-delivery-protocol
description: >-
  Check Account Control's DraftDelivery lease deadlines, crash and shutdown recovery,
  per-account quarantine, and remote draft reconciliation. Run after changing delivery
  state transitions, scheduler_tick, execute_leased_delivery, reconcile_delivery_via_probe,
  manual_reconcile_delivery, lease acquisition, or ShutdownCoordinator::begin_shutdown.
---

# Verify delivery protocol

Run the bounded state model against the Rust source in the working tree.

```powershell
python -B .agents/skills/verify-delivery-protocol/scripts/model_check.py
```

The checker exits 0 when every property passes and exits 1 when it finds a counterexample. It prints the extracted source facts and the shortest trace for each failed property. Use repeatable `--check NAME` arguments to select properties and `--json` for machine-readable output.

## Reproduce the lease regression

Read the former scheduler from Git with the current checker. This command exits 1 with counterexamples to both selected properties.

```powershell
python -B .agents/skills/verify-delivery-protocol/scripts/model_check.py --git-ref 710d01c --check AtMostOnceRemoteDraft --check SubmitStartsBeforeLeaseExpiry
```

The old tick sampled its clock before awaiting reconciliation and account canaries. A worker could reach `Submitting` after its persisted lease expired, because its relative timeout started only when it invoked the runner. A second tick could then recover the row and record `Absent` before the old runner saved a draft. The retry could save a second draft.

## Properties

| Property | Modeled behavior |
| --- | --- |
| `QuarantinedAccountNeverLeased` | The scheduler acquires leases only on active accounts. |
| `CrashDuringSubmittingRecoversToAmbiguous` | Recovery of an interrupted `Submitting` row enters `Ambiguous`. |
| `DeliveredIsTerminal` | Concurrent transitions preserve a recorded `Delivered` state. |
| `NoUnreconciledRetryAfterSubmitting` | A worker error after a remote save cannot directly schedule another attempt from `Submitting`. |
| `AtMostOnceRemoteDraft` | The explored interleavings save at most one remote draft per delivery. |
| `SubmitStartsBeforeLeaseExpiry` | `UploadAndSaveDraft` starts while the original lease has time remaining. |

## State space and assumptions

- The model covers one account, one delivery, two workers, two concurrent reconciliation probes, and three submission attempts. Three attempts let the checker find a stale `Absent` response for attempt one that would schedule a third submission after attempt two saved remotely.
- Clock steps elapse independently of task polling during preflight, browser admission, submission, and retry backoff. The clock uses three lease steps, one safety margin step, and one backoff step. These are relative intervals. Rust uses the persisted expiry, a monotonic cap, and a margin equal to the smaller of five seconds and half the lease.
- The model covers both built-in browser admission with two slots and the single slot from a shared external profile lock. It assumes one process owns the data directory and SQLite `Immediate` transactions serialize the modeled writes. Before recording `Submitting`, the store checks the lease token, current account binding and preflight, and samples the shutdown and deadline guard inside that transaction. Ordinary recovery waits for the previous tick's workers to release the scheduler lock.
- The model treats each completed cancellation or process stop as the end of that worker's remote effects. An external browser or server request that can still save a draft after the worker stops falls outside this assumption. The checker also assumes a definitive probe observes the draft box accurately at the instant it reads it. It models delayed application of accurate results, which must still match the attempt and reconciliation counters.
- The model abstracts the account binding as fixed within each run. Source extraction checks that the reconciliation transaction compares the binding revision as well. The Rust tests cover binding changes. The model allows an operator who verifies an existing draft to mark it delivered.

## Synchronize with Rust

Review the owning files whenever this check fails after a protocol change.

- `orchestrator.rs` owns the scheduler lock, admission timeout, monotonic deadline, reconciliation and manual completion.
- `store.rs` owns persisted lease times, per-lease fencing, expiry recovery and the guarded reconciliation write.
- `domain.rs` defines allowed status transitions. `runners.rs` owns browser admission and subprocess cancellation. `shutdown.rs` owns forced recovery.

The checker recognizes these source structures and applies them to the abstract state transitions. After a refactor, trace the reported actions through the Rust awaits, store transaction and error paths. If the code moved without a behavior change, update the source extraction and rerun both the working tree and the Git regression check. If the trace corresponds to the new code, repair the protocol and rerun the same checks. [model_check.py](./scripts/model_check.py)
