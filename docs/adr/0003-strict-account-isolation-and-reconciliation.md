---
status: accepted
---

# Strict Per-Account Isolation, Quarantine, and Remote Reconciliation

To ensure a failure or anti-bot challenge on one creator account never cascades into sibling accounts or triggers duplicate submissions on retry, we enforce three hard invariants at the account and delivery boundaries:

1. **Exclusive Proxy Binding**: Every active `Channel Account` must bind to its own operator-supplied static `Proxy Endpoint` (never shared across accounts); only a single explicitly flagged `dev` account may run direct without a proxy.
2. **Account Quarantine**: Authentication expiry, CAPTCHA, or account-level risk errors immediately quarantine only the affected `Channel Account` and freeze its remaining queue without impacting other accounts.
3. **Reconcile Before Retry**: Any `Draft Delivery` interrupted in flight transitions to an ambiguous state and must query the platform's remote draft box before retrying; if reconciliation itself fails past threshold, it halts for manual operator verification rather than risking a duplicate draft.

## Considered Options

- **Strict per-account isolation + reconcile-first state machine (chosen)**: Adds state-machine complexity and requires remote readback logic per platform, but protects irreplaceable creator accounts from correlated bans and duplicate-post incidents.
- **Best-effort retry with shared egress**: Much faster to prototype, but unacceptable for stateful creator accounts where correlated IPs or blind retries cause permanent account damage.
