# Phase 1: Xiaohongshu Image-Text Multi-Account Vertical Slice

Status: ready-for-agent

## Problem Statement

An **Operator** managing 10 to 30 creator accounts across multiple social platforms faces three compounding failures when scaling content output:

1. **Correlated account risk and brittle manual operations**: Reusing browser environments or network egress across multiple **Channel Account**s triggers platform anti-bot challenges, session invalidation, or correlated account bans. Handling login renewal, CAPTCHA challenges, and creator-backend form uploads manually does not scale.
2. **Duplication penalties and low-control AI generation**: Sending identical copy or imagery to sibling **Channel Account**s on the same platform triggers duplication suppression, while asking image models to directly draw text-heavy graphics yields broken Chinese typography and clipped overlays.
3. **Unrecoverable partial failures**: Long-running workflows that span AI generation, human review, scheduled upload, and platform saving break on process crashes, network timeouts, or ambiguous responses—risking duplicate submissions or silent failures with no way to verify what the platform actually saved.

Before generalizing across four platforms and short-form video, the **Operator** needs a deep, proven end-to-end vertical slice on the strictest first target: **Xiaohongshu image-text content**.

## Solution

Build a local-first, single-node system anchored by a **Rust core backend** and a **local TypeScript Web console** that takes a single **Brief** from an **Operator** through a deterministic, crash-safe pipeline and delivers differentiated, platform-ready **Platform Rendition**s into each target **Channel Account**'s Xiaohongshu draft box (**Draft Delivery**):

- **Identity & Isolation**: Manage **Persona**s, **Channel Account**s, and exclusive **Proxy Endpoint**s with application-level AEAD encryption for persisted sessions and proxy credentials. Isolate failures per account through **Account Quarantine** so one blocked account never interrupts sibling accounts.
- **Structured Generation & Deterministic Rendering**: Route OpenAI-compatible AI calls by task role to turn a **Brief** into a **Canonical Asset** and per-account **Account Variant**s. Synthesize 3:4 Xiaohongshu image cards deterministically from HTML/CSS templates (pure typographic cards first, with optional photo/text-free image slots) via a stateless TypeScript rendering runner, validated against Xiaohongshu UI safe zones.
- **Automated Quality & Safety Gates**: Enforce a deterministic **Compliance Gate** (local prohibited-term rules, platform formatting limits, and mandatory AI-generated content disclosure) and a **Deduplication Gate** (cross-variant similarity within the same **Brief** plus each **Channel Account**'s trailing 30-day delivery history), automatically retrying differentiation up to twice before flagging unresolved items for human judgment.
- **Human Oversight & Safe Delivery**: Pause at a **Human Review Gate** so the **Operator** inspects actual rendered cards, edits copy, regenerates cards, and approves or rejects individual variants. Execute approved **Draft Delivery** jobs with jittered scheduling, idempotency keys, mandatory **Delivery Reconciliation** after ambiguous failures, human takeover for CAPTCHA/login challenges, and daily read-only **Canary Probe**s.
- **Evidence-Driven Spikes First**: Before locking down architecture choices that experiments can settle (anti-detect browser engine & transport, durable execution engine, card rendering pipeline, and deduplication thresholds), run bounded verification spikes against real Xiaohongshu creator-backend traces and select options based on observed data.

## User Stories

### Identity, Persona, Proxy & Security Management

1. As an **Operator**, I want to create, edit, and archive a **Persona** with its topic positioning, tone of voice, and visual style preset, so that generated **Account Variant**s remain stylistically consistent.
2. As an **Operator**, I want to register a **Channel Account** on Xiaohongshu linked to a **Persona**, so that I can manage up to 30 accounts in one local workspace.
3. As an **Operator**, I want to import and manage static HTTP or SOCKS5 **Proxy Endpoint**s with credentials, so that every **Channel Account** can use dedicated network egress.
4. As an **Operator**, I want the system to reject assigning the same **Proxy Endpoint** to more than one **Channel Account**, so that cross-account network correlation is prevented by construction.
5. As an **Operator**, I want the system to refuse remote execution for any **Channel Account** lacking a bound **Proxy Endpoint** unless it is a single explicitly flagged development account, so that accidental direct-IP leaks cannot occur.
6. As an **Operator**, I want to initiate an interactive login session for a **Channel Account** through the local Web console and save its encrypted session state automatically after I complete QR or SMS login, so that subsequent deliveries do not require repeated logins.
7. As an **Operator**, I want all persisted **Channel Account** session states and **Proxy Endpoint** credentials encrypted at rest using AEAD with an externally supplied master key, so that a leaked local data directory or accidental backup never exposes live credentials in plaintext.
8. As an **Operator**, I want the Rust core to fail fast at startup if the encryption master key is missing or invalid, so that the system never silently falls back to plaintext persistence.

### Brief Submission & AI Content Generation

9. As an **Operator**, I want to configure OpenAI-compatible provider endpoints, API keys, and model identifiers independently per task role (master generation, account differentiation, semantic embedding, and optional image generation), so that I can mix providers and control per-item cost.
10. As an **Operator**, I want to submit a **Brief** containing a topic description, target **Channel Account** selection, optional reference text or links, optional raw images, and an optional toggle to pause after **Canonical Asset** generation, so that I control every production run from a single form.
11. As an **Operator**, I want the system to generate a schema-validated **Canonical Asset** from my **Brief** via structured outputs and automatically retry malformed model responses up to a bounded limit, so that downstream steps never break on unstructured prose.
12. As an **Operator**, I want to optionally inspect and edit the **Canonical Asset** before fan-out when I enabled the master-review toggle on a **Brief**, so that I can correct editorial direction before rendering variants for multiple accounts.
13. As an **Operator**, I want the system to derive a distinct **Account Variant** from the **Canonical Asset** for each selected **Channel Account** tailored to its **Persona**, so that sibling accounts do not emit identical wording.

### Deterministic Media Synthesis & Platform Rendition

14. As an **Operator**, I want to choose from built-in 3:4 Xiaohongshu pure typographic card templates (such as checklist, breakdown, and headline-card styles) for each **Persona** or **Brief**, so that Chinese typography is crisp, legible, and reproducible without AI text artifacts.
15. As an **Operator**, I want templates to expose optional image slots that accept raw photos attached to a **Brief** or text-free illustrations from an optional image model before code-driven text overlay, so that mixed photo-and-text carousels work cleanly without letting image models draw Chinese characters.
16. As an **Operator**, I want each **Account Variant** synthesized into a **Platform Rendition** containing a 3:4 cover card, 3 to 8 interior cards, platform-bounded title, body copy, hashtags, and an AI-generated content disclosure flag enabled by default, so that every deliverable satisfies Xiaohongshu's structural and disclosure requirements.
17. As an **Operator**, I want every rendered **Platform Rendition** automatically checked for resolution, aspect ratio, file size limits, text overflow, and Xiaohongshu UI safe-zone clearance, so that interactive buttons or caption overlays never obscure card text.

### Compliance & Deduplication Gates

18. As an **Operator**, I want to manage a local prohibited-term and regex ruleset in the Web console, so that I can enforce domain-specific and Xiaohongshu-specific compliance rules without waiting on external moderation vendors.
19. As an **Operator**, I want every **Account Variant** and **Platform Rendition** evaluated by the **Compliance Gate** for prohibited terms, field length limits, hashtag counts, and mandatory AI disclosure before review, so that violations are caught and highlighted before touching any creator backend.
20. As an **Operator**, I want the **Deduplication Gate** to compare every **Account Variant** and its rendered cards against all sibling variants of the same **Brief** and against the target **Channel Account**'s trailing 30-day delivery history using both semantic text similarity and local perceptual image hashing (pHash), so that matrix duplication and self-repetition are measurably blocked.
21. As an **Operator**, I want items that fail the **Compliance Gate** or **Deduplication Gate** to automatically trigger targeted rewriting and template re-rendering up to 2 times, so that recoverable issues self-heal without manual intervention.
22. As an **Operator**, I want items that still fail after 2 automated retries to enter the **Human Review Gate** flagged in red with exact matched terms or similarity scores rather than being silently dropped or auto-delivered, so that I retain final editorial control.

### Human Review Gate & Scheduling

23. As an **Operator**, I want a review queue in the local Web console displaying each pending **Platform Rendition** with full 3:4 card previews, title, body, hashtags, AI disclosure state, and gate scores, so that I can evaluate the exact output before upload.
24. As an **Operator**, I want to edit an **Account Variant**'s title, body, tags, or template choice directly inside the **Human Review Gate** and trigger immediate deterministic re-rendering and gate re-evaluation, so that minor fixes do not require restarting the entire **Brief**.
25. As an **Operator**, I want to approve individual **Platform Rendition**s, batch-approve clean items, or reject individual variants without blocking sibling **Channel Account**s from the same **Brief**, so that review scales smoothly across 10 to 30 accounts.
26. As an **Operator**, I want approved **Draft Delivery** jobs scheduled with configurable per-account rate caps, global browser concurrency limits, and randomized jitter windows, so that multiple accounts never fire simultaneously on sharp clock boundaries.

### Draft Delivery, Quarantine, Reconciliation & Canary Probes

27. As an **Operator**, I want each **Draft Delivery** to upload media, fill metadata, apply the AI-generated content disclosure setting, save to Xiaohongshu's draft box (or private-only fallback if drafts are unavailable), and persist the platform's returned remote draft identifier, so that I can safely inspect drafts in the creator backend before publishing publicly.
28. As an **Operator**, I want every **Draft Delivery** to carry a deterministic idempotency key derived from the **Channel Account** and **Platform Rendition** version, so that retries can be unambiguously correlated against remote drafts.
29. As an **Operator**, I want a **Channel Account** that encounters expired authentication, a CAPTCHA, or an account-level risk prompt to immediately enter **Account Quarantine**, halting only that account's queued deliveries while all other accounts continue unaffected, so that one account's issue never causes cascading failures.
30. As an **Operator**, I want to receive an immediate Web console alert (and optional outbound Webhook payload) when a **Channel Account** enters **Account Quarantine**, and be able to summon or attach to its live browser window to solve the challenge and explicitly resume the account from its paused step, so that human takeover is fast and lossless.
31. As an **Operator**, I want the system to persist workflow state durably across abrupt process crashes (`kill -9`) or network dropouts, so that in-flight runs recover cleanly on restart without losing approved work.
32. As an **Operator**, I want any **Draft Delivery** interrupted after submission starts to enter an ambiguous state on restart and execute **Delivery Reconciliation** against the remote draft box before any retry is permitted, converging to delivered if the remote draft exists, retrying only if confirmed absent, and halting for manual reconciliation if lookup fails past threshold, so that duplicate drafts are impossible.
33. As an **Operator**, I want a daily read-only **Canary Probe** per active **Channel Account** that checks session validity and creator-backend DOM/API expectations, alerting me proactively when a session expires or Xiaohongshu changes its creator interface.
34. As an **Operator**, I want to view full per-job execution timelines, error classifications, remote draft identifiers, and gate telemetry in the local Web console, so that every delivery outcome is auditable.

### Evidence-Driven Verification Spikes

35. As an **Operator**, I want the system to validate four bounded spikes before locking down production implementation—(1) Xiaohongshu creator-backend trace & browser runner comparison, (2) durable workflow engine comparison under `kill -9`, (3) card rendering quality & safe-zone comparison, and (4) deduplication threshold calibration—so that high-lock-in choices rest on measured evidence rather than assumptions.

## Implementation Decisions

### Architectural Boundaries & Modules (Respecting ADR-0001 through ADR-0005)

- **Single Rust Core Backend**: Owns 100% of business state, domain invariants, durable workflow orchestration, scheduling, idempotency, **Delivery Reconciliation**, AEAD secret encryption, OpenAI-compatible AI client routing, local **Compliance Gate**, local **Deduplication Gate** (cosine similarity + local pHash), Webhook alert dispatch, and the local HTTP API consumed by the Web console.
- **Stateless Python Browser Thin Runner**: Invoked by the Rust core over a strongly typed JSON request/response contract (stdio or local IPC). Holds zero business state, zero retry policy, and zero persistent credential ownership—Rust decrypts and supplies ephemeral session/proxy parameters per execution and persists returned updated session state back through the encrypted vault. Supports interactive visible-window handoff for initial login and **Account Quarantine** CAPTCHA takeover.
- **Stateless TypeScript Card Rendering Thin Runner**: Invoked by the Rust core over a strongly typed JSON contract to render structured card payloads into 3:4 PNG/JPEG assets using shared HTML/CSS templates and bundled Chinese fonts, plus UI safe-zone overlay validation. Shares template definitions with the local TypeScript Web console preview and establishes the seam for future video composition.
- **Local TypeScript Web Console**: Single-operator UI backed exclusively by the Rust HTTP API. Covers **Persona** / **Channel Account** / **Proxy Endpoint** management, interactive login & **Account Quarantine** takeover triggers, **Brief** submission, **Human Review Gate** card preview and inline edit-rerender, prohibited-term ruleset editing, **Canary Probe** health status, and delivery audit logs.

### Core Domain State Machines & Invariants

- **Channel Account Lifecycle**: `PendingAuth` → `Active` ↔ `Quarantined` (on auth expiry, CAPTCHA, or account-level risk) → `Archived`. Only `Active` accounts accept new execution leases; entering `Quarantined` immediately pauses all queued **Draft Delivery** jobs for that **Channel Account** without affecting sibling accounts.
- **Content Production & Gate Flow**: `BriefSubmitted` → `CanonicalGenerating` → (`CanonicalReviewPending` if optional master review enabled) → `VariantGenerating` → `RenditionRendering` → `Gating` (**Compliance Gate** + **Deduplication Gate**; up to 2 targeted auto-rewrite/rerender loops on failure) → `HumanReviewPending` (**Human Review Gate**, showing gate failures in red if retries exhausted) → `Approved` | `Rejected`.
- **Draft Delivery & Reconciliation State Machine**: `Scheduled` (with jittered run-at timestamp and per-account + global concurrency caps) → `Leased` → `Uploading` → `Submitting` → `Delivered` (persisting `remote_draft_id`).
  - Pre-submit transport failures retry with exponential backoff + jitter.
  - Crashes, timeouts, or unknown errors during or after `Submitting` transition to `Ambiguous`.
  - On recovery, `Ambiguous` MUST invoke **Delivery Reconciliation** (remote draft-box lookup using deterministic title/idempotency markers). Confirmed present → `Delivered`; confirmed absent → retry with backoff; reconciliation failure beyond threshold → `NeedsManualReconciliation` (never blindly re-submits).
- **Exclusive Proxy Invariant**: Enforced at database uniqueness and domain validation levels—at most one active **Channel Account** per **Proxy Endpoint**; zero proxy permitted only for a single account explicitly flagged as `dev_direct`.
- **Mandatory AI Disclosure Default**: Every **Platform Rendition** defaults to `ai_disclosure_enabled = true`, validated by the **Compliance Gate** and propagated into the Xiaohongshu creator draft payload.
- **Encrypted Secret Storage**: Persisted browser session blobs and proxy credentials are encrypted at the application layer in Rust using AEAD (AES-256-GCM or XChaCha20-Poly1305) with unique nonces per write; the master key is loaded strictly from environment configuration or Windows Credential Manager, never stored in the database or source control.

### Key Module Contracts (Logical Interfaces)

- **Channel Provider Abstraction (Post-Spike Extraction)**: Designed *after* capturing real Xiaohongshu creator-backend HAR/Trace evidence, exposing four uniform operations to the Rust orchestrator: `verify_session` (used by **Canary Probe**), `upload_and_save_draft` (returns `remote_draft_id` or structured challenge/auth/transient error taxonomy), `reconcile_draft` (queries remote draft box for an idempotency signature), and `open_interactive_session` (for login and **Account Quarantine** takeover).
- **AI Role Router Contract**: Maps logical roles (`canonical_writer`, `variant_adapter`, `embedding`, `optional_image_gen`) to independent OpenAI-compatible base URLs, API keys, models, temperature, and JSON Schema enforcement with structured retry on schema violation.
- **Compliance & Deduplication Contracts**:
  - **Compliance Gate** returns pass/fail plus structured violation spans (prohibited keyword/regex matches, character/tag limits, missing AI disclosure). Pluggable interface reserved for optional third-party moderation APIs later.
  - **Deduplication Gate** computes pairwise text embedding cosine similarity and cover/interior image pHash Hamming distance across (a) all sibling **Account Variant**s of the same **Brief** and (b) the target **Channel Account**'s trailing 30-day delivered history.
- **Outbound Alert Webhook Contract**: Emits structured JSON notifications on `AccountQuarantined`, `NeedsManualReconciliation`, and `CanaryProbeFailed`, enabling later Feishu/WeCom/Telegram integration without coupling Phase 1 to any IM platform.

### Spike-First Technical Selection Protocol

Before committing final production dependencies, execute four time-boxed spikes and record winning selections (updating ADRs if any choice carries lock-in):

1. **Spike 1 — Xiaohongshu Evidence & Browser Runner**: Capture real Xiaohongshu creator-backend image-text draft traces; benchmark Camoufox vs. Playwright persistent contexts and pure DOM automation vs. browser-hosted authenticated requests on external fingerprint isolation, 48–72 hour session survival, RAM/CPU footprint, and UI breakage resilience.
2. **Spike 2 — Durable Orchestration under Crash**: Benchmark a Rust-embedded relational durable state machine (SQLite WAL or local PostgreSQL with transactional worker leases) against Temporal for `kill -9` resume fidelity, **Human Review Gate** suspension/resume ergonomics, and local single-node operational footprint.
3. **Spike 3 — Deterministic Card Rendering**: Benchmark HTML/CSS rendering pipelines (such as Satori + rasterizer vs. headless browser screenshot rendering) for Chinese font fidelity, complex layout wrapping, 3:4 Xiaohongshu safe-zone overlay accuracy, and per-card render latency/memory.
4. **Spike 4 — Deduplication Threshold Calibration**: Evaluate rewrite prompts and template variations on representative sample briefs to calibrate cosine similarity and pHash Hamming distance thresholds that reliably separate sibling variants without degrading topical fidelity.

## Testing Decisions

### What Makes a Good Test Here

- Tests assert **external observable behavior** through high-level contracts and never assert internal helper calls, private state layouts, or mocked database queries.
- All stateful core logic—persistence, durable state transitions, AEAD encryption/decryption, **Compliance Gate**, **Deduplication Gate** (pHash + cosine similarity), **Account Quarantine** isolation, and **Delivery Reconciliation**—runs against **real local implementations** in automated tests.

### Agreed Testing Seams (1 Entry Point + 3 Outer Boundaries)

- **Primary Test Entry Point**: The **Rust Core HTTP API / Application Service boundary** (identical to the contract consumed by the local Web console). Integration tests drive entire lifecycles here: registering **Persona**s/**Channel Account**s/**Proxy Endpoint**s, submitting a **Brief**, gating, approving/editing at the **Human Review Gate**, simulating process restart, triggering scheduled deliveries, and inspecting audit state.
- **Outer Seam 1 — OpenAI-Compatible AI HTTP Boundary**: Replaced in automated tests with a local HTTP mock server returning deterministic schema-valid payloads, malformed JSON (to verify structured retry), rate limits, or timeouts.
- **Outer Seam 2 — Thin Runner JSON Contract Boundary (Rust ↔ Python Browser Runner / TypeScript Card Renderer)**:
  - *Automated integration tests*: Replace the runners behind the typed process/IPC contract with deterministic test doubles that simulate successful **Draft Delivery** (`remote_draft_id`), expired cookies, CAPTCHA triggers (**Account Quarantine**), mid-submit crashes/timeouts (`Ambiguous`), and remote draft-box lookups (`Delivery Reconciliation` returning present / absent / lookup failure).
  - *Contract & visual regression tests*: Run the real TypeScript card renderer against golden briefs, asserting exact dimensions, file limits, zero text overflow, and Xiaohongshu 3:4 UI safe-zone clearance via visual snapshot comparison.
  - *Live platform acceptance tests (manual/scheduled)*: Run the real Python browser runner against real Xiaohongshu test accounts in draft-box mode with fault injection (network drop, `kill -9`, forced session invalidation) and daily read-only **Canary Probe** checks.
- **Outer Seam 3 — System Clock Boundary**: Injectable clock trait at the outermost wiring layer so tests deterministically verify jittered scheduling, per-account rate caps, trailing 30-day deduplication history windows, and daily **Canary Probe** triggers without wall-clock sleeps.

### Modules Under Test & Prior Art

- **Modules tested**: Rust Core API & Workflow Orchestrator (end-to-end via HTTP boundary), AEAD Secret Vault (round-trip & missing-key fail-fast), **Compliance Gate** & **Deduplication Gate** (real text similarity + real pHash), **Account Quarantine** & **Delivery Reconciliation** fault-injection suite, TypeScript Card Renderer (real visual/safe-zone snapshots), and Python Xiaohongshu Browser Runner (real draft-box & canary acceptance suite).
- **Prior art**: This is a greenfield repository with no existing test suite; the 1-entry + 3-seam integration and contract testing architecture defined here establishes the repository's canonical testing precedent.

## Out of Scope

- **Other target platforms & short-form video**: Douyin, Bilibili, Kuaishou adapters, FFmpeg/Remotion video composition, and audio/subtitle pipelines (deferred until the Xiaohongshu image-text vertical slice passes acceptance).
- **Automated public publishing**: Direct public posting without human final publish confirmation (deferred behind 7-day draft-delivery stability acceptance per ADR-0002).
- **Post-publish analytics & feedback loops**: Pulling views, likes, saves, or comments back into AI prompt optimization (explicitly moved to Phase 2).
- **Automated trend/competitor scraping**: External hot-topic discovery or benchmark-account crawlers.
- **Distributed multi-node infrastructure**: Cloud multi-worker orchestration, remote noVNC streaming clusters, object storage migration, and multi-tenant RBAC.
- **External commercial integrations**: Automated residential proxy purchasing/rotation APIs and paid cloud content-moderation APIs (only clean extension seams are reserved).

## Further Notes

- **Local Toolchain Prerequisite**: Host exploration confirmed `git`, `node v24`, `pnpm`, `python 3.13`, `uv`, and `docker` are already installed, whereas `rustc`/`cargo`/`rustup` are not yet installed and must be provisioned before scaffolding the Rust core. (`ffmpeg`/`ffprobe` are also absent and not required for Phase 1 image-text.)
- **Live Test Asset Cadence**: Full dual-account isolation acceptance requires at least 2 Xiaohongshu test accounts bound to 2 independent static **Proxy Endpoint**s plus 1 OpenAI-compatible API key. If only 1 test account is available initially, Spike 1 and crash-reconciliation validation proceed on the single `dev_direct` account first, while dual-account parallel isolation and quarantine acceptance run once the second account and exclusive proxies are provisioned—never faked with mock data.
- **Objective Phase 1 Exit Criteria**:
  1. 7-day stability run (or compressed equivalent with explicit fault injection: network drop, `kill -9`, forced session expiry) in Xiaohongshu draft-box mode with 0 duplicate drafts, 100% `remote_draft_id` reconciliation accuracy, zero cross-account spillover during **Account Quarantine**, and 100% lossless resume after operator challenge takeover.
  2. Dual-account parallel run verified via external fingerprint/IP checkers to have independent egress IP, timezone, and browser fingerprint hashes.
  3. 100% of rendered **Platform Rendition**s pass media dimension/size verification, Xiaohongshu 3:4 UI safe-zone overlay inspection, **Compliance Gate** AI disclosure enforcement, and calibrated **Deduplication Gate** thresholds.
