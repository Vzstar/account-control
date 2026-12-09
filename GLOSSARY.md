# Account Control

A multi-account content production and cross-platform delivery system that turns structured briefs into differentiated, platform-ready media and safely delivers them to creator accounts under human oversight.

## Language

### Identity & Governance

**Operator**:
A person who submits a **Brief**, reviews content at a **Human Review Gate**, and takes over authentication or anti-bot challenges for a **Channel Account**.
_Avoid_: User, admin, account

**Persona**:
A distinct editorial identity defining topic positioning, tone of voice, and visual style across one or more platforms.
_Avoid_: Account, IP, group

**Channel Account**:
A single real creator account on a specific target platform belonging to one **Persona**, bound to an exclusive **Proxy Endpoint** and isolated browser session state.
_Avoid_: Account, sub-account, session

**Proxy Endpoint**:
An operator-supplied static network egress (HTTP or SOCKS5) exclusively assigned to at most one **Channel Account** to prevent cross-account network correlation.
_Avoid_: IP pool, VPN, proxy server

**Account Quarantine**:
A protective suspended state applied to a single **Channel Account** when authentication expires or anti-bot challenges trigger, halting only that account's queued deliveries until an **Operator** restores it.
_Avoid_: Ban, pause, lock

### Content Model

**Brief**:
The initial topic instruction and optional reference text or raw media provided by an **Operator** to start content production.
_Avoid_: Prompt, task, requirement

**Canonical Asset**:
The structured, platform-agnostic master content generated from a **Brief** before account differentiation or platform formatting.
_Avoid_: Source article, master draft, raw output

**Account Variant**:
A differentiated version of a **Canonical Asset** adapted for a specific **Channel Account** to match its **Persona** and avoid cross-account duplication penalties.
_Avoid_: Copy, rewrite, duplicate

**Platform Rendition**:
The final media and metadata bundle synthesized from an **Account Variant** to satisfy a target platform's aspect ratio, length, safe-zone, and disclosure rules.
_Avoid_: Final post, rendered card, export

### Delivery & Oversight

**Compliance Gate**:
An automated pre-review check verifying that each **Account Variant** and **Platform Rendition** satisfies local prohibited-term rules, platform formatting limits, and mandatory AI-generated content disclosures.
_Avoid_: Content filter, moderation

**Deduplication Gate**:
An automated similarity check comparing each **Account Variant** and its **Platform Rendition** against sibling variants of the same **Brief** and the target **Channel Account**'s recent delivery history before human review.
_Avoid_: Plagiarism check, filter

**Human Review Gate**:
A workflow pause point placed after **Platform Rendition** synthesis, the **Compliance Gate**, and the **Deduplication Gate** (and optionally after **Canonical Asset** generation) where an **Operator** inspects, edits, approves, or rejects items before delivery.
_Avoid_: Approval popup, manual check

**Draft Delivery**:
An idempotent delivery of a **Platform Rendition** into a **Channel Account**'s creator draft box (or private-only state), tracked against the platform's remote draft identifier.
_Avoid_: Publish, post, push

**Delivery Reconciliation**:
The mandatory remote draft-box lookup performed when a **Draft Delivery** enters an ambiguous state after crash or timeout, proving whether the remote draft already exists before any retry is permitted.
_Avoid_: Sync, retry check, polling

**Canary Probe**:
A scheduled read-only health check run against a **Channel Account**'s target platform to detect expired sessions or creator-backend breaking changes before queued deliveries fail.
_Avoid_: Heartbeat, ping, healthcheck
