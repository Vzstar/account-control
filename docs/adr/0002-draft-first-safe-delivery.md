---
status: accepted
---

# Draft-First Safe Delivery with Mandatory AI Disclosure

To protect creator accounts from irreversible bans or silent shadowbans during early automation, Phase 1 delivery terminates at the target platform's draft box (or private-only state) and enables platform-required AI-generated content disclosures by default.

## Considered Options

- **Draft-first delivery + default AI disclosure (chosen)**: Lets the full upload, metadata validation, failure recovery, and remote reconciliation loop run against real creator backends without risking accidental public spam; a separate human confirmation step promotes drafts to public posts.
- **Direct public publishing after internal HITL approval**: Removes the final manual publish click, but exposes accounts to immediate public incidents if platform UI changes, silent copy mismatches, or incomplete disclosure flags occur.

## Consequences

- Idempotency reconciliation in Phase 1 checks the platform's remote draft box (and private works list where drafts are unsupported) rather than only public feeds.
- Re-enabling automated public publishing later will be an explicit opt-in capability gated behind 7-day stability acceptance criteria.
