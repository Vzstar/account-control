# Spike 2 Report — Durable Orchestration Under Abrupt Crash (`kill -9` / `TerminateProcess`)

## Decision

Select **embedded SQLite WAL (`PRAGMA journal_mode = WAL; PRAGMA synchronous = FULL`) + transactional worker leases** inside the single Rust core binary over Temporal for Phase 1 local-first single-node execution (ADR-0001).

## Experiment Harness

- **Binary under test**: `crates/account-control-core/src/bin/spike2-crash-worker.rs`
- **Reproducible test**: `cargo test --test spike2_crash_recovery -- --nocapture` (`crates/account-control-core/tests/spike2_crash_recovery.rs`)
- **Procedure (10 independent trials)**:
  1. Initialize a fresh SQLite WAL database with an authenticated `ChannelAccount`, approved `AccountVariant`, rendered `PlatformRendition`, and due `DraftDelivery`.
  2. Spawn `spike2-crash-worker` as a separate OS child process sharing the same SQLite WAL database file.
  3. Wait until the child acquires a transactional lease (`BEGIN IMMEDIATE`), durably advances the row `scheduled -> leased -> uploading -> submitting`, and prints `SUBMITTING:<delivery_id>`.
  4. Abruptly kill the child process via OS termination (`Child::kill()`, `TerminateProcess` on Windows / `SIGKILL` on POSIX) with zero graceful shutdown or WAL checkpoint.
  5. Open a cold `Store` + `Orchestrator` on the same DB file, run `startup_recover()`, then run `scheduler_tick()` to trigger mandatory `DeliveryReconciliation` (`reconcile_draft`) across 5 `found` trials (remote draft already saved before crash) and 5 `absent` trials (remote draft never saved before crash).

## Measured Results (10 Trials)

| Metric | Measured Result |
| --- | --- |
| Total OS-kill trials | 10 (5 `found`, 5 `absent`) |
| SQLite WAL corruption / lost rows | 0 / 10 |
| Interrupted `submitting` rows recovered to `ambiguous` | 10 / 10 (100%) |
| Duplicate `upload_and_save_draft` submissions | **0** |
| Cold reopen + `startup_recover()` + `DeliveryReconciliation` latency (min) | **27.81 ms** |
| Cold reopen + `startup_recover()` + `DeliveryReconciliation` latency (median) | **30.85 ms** |
| Cold reopen + `startup_recover()` + `DeliveryReconciliation` latency (max / p95) | **33.99 ms** |

### What Bounds the Latency Number

- Measured wall-clock time covers SQLite WAL recovery on `Connection::open`, schema migration check, `BEGIN IMMEDIATE` lease recovery, and one `reconcile_draft` round-trip against an in-process deterministic `BrowserRunner` double.
- On live Xiaohongshu creator backends, wall-clock reconciliation will be dominated by browser startup and remote DOM/API readback (seconds), not SQLite WAL recovery (~31 ms). The benchmark proves that local durability and state-machine recovery add negligible overhead while guaranteeing zero duplicate drafts.

## Comparison: Embedded SQLite WAL vs Temporal (ADR-0001 Local-First Single Node)

| Criterion | Embedded SQLite WAL + Transactional Leases (Chosen) | Self-Hosted Temporal Server |
| --- | --- | --- |
| `kill -9` resume fidelity | 100% (`synchronous=FULL` commits `submitting` before runner call; startup recovers to `ambiguous`) | 100% (event-sourced history replay) |
| Human Review Gate suspension | Native DB status (`human_review_pending`) lasting hours/days with zero memory footprint and trivial inline edits | Long-lived open workflows + Signals/Updates; requires workflow versioning when schema changes |
| Local operational footprint | **0 extra services**, 0 Docker containers, 0 background ports, ~15 MB RAM | Temporal Server + Postgres/Cassandra + Web UI (~800 MB–1.5 GB RAM + Docker dependency) |
| Windows operator UX | Single native `.exe` + local file backup | Docker Desktop / WSL2 lifecycle fragility on Windows workstations |
| Multi-node migration path | Clean `Store` / `Orchestrator` trait boundaries allow extracting Postgres + remote workers if scale exceeds 30 accounts | Native multi-worker horizontal scale from day one (unneeded for 10–30 accounts) |

## Conclusion

Embedded SQLite WAL with `BEGIN IMMEDIATE` transactional leases and the `submitting -> ambiguous -> reconcile_draft` state machine satisfies every Phase 1 durability and zero-duplicate invariant at ~31 ms local recovery latency with zero external infrastructure.
