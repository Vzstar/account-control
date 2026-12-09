---
status: superseded by ADR-0006
---

# Local-First Single-Node Architecture for 10–30 Channel Accounts

To keep operational overhead low and allow an operator to directly take over local browser windows during login or anti-bot challenges, we will design the system as a local-first single-node deployment sized for 10–30 accounts rather than a distributed multi-worker cloud cluster.

## Considered Options

- **Local-first single node (chosen)**: Simplifies state persistence, local browser debugging, and direct human takeover of CAPTCHA/QR flows, while keeping clean worker/storage boundaries so remote workers can be extracted later if scale exceeds a single machine.
- **Cloud-native distributed cluster**: Supports 50–500+ accounts from day one, but forces immediate investment in remote noVNC/CDP streaming, distributed queues, object storage, and multi-node observability before a single platform flow is proven.

## Consequences

- Browser concurrency is bounded by local host CPU/RAM, requiring an explicit concurrency cap in the scheduler.
- Account credentials, session state, and rendered media live on local encrypted storage/disk in Phase 1 and must sit behind storage abstractions if migrated to cloud later.
