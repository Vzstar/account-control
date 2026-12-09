# Shared Wire Contracts (Phase 1: Xiaohongshu Image-Text Vertical Slice)

This document is the single source of truth for data shapes shared across the Rust core backend, the stateless Python browser runner, the stateless TypeScript card renderer, and the local TypeScript Web console (ADR-0004).

All domain terms match `GLOSSARY.md`.

## 1. Core Domain Enums & Data Shapes

- `Platform`: `"xiaohongshu"`
- `ChannelAccountStatus`: `"pending_auth" | "active" | "quarantined" | "archived"`
- `ProxyScheme`: `"http" | "socks5"`
- `BriefStatus`: `"submitted" | "canonical_generating" | "canonical_review_pending" | "fanning_out" | "ready_for_review" | "completed" | "failed"`
- `VariantStatus`: `"generating" | "rendering" | "gating" | "human_review_pending" | "approved" | "rejected"`
- `DraftDeliveryStatus`:
  - `"scheduled"`
  - `"leased"`
  - `"uploading"`
  - `"submitting"`
  - `"ambiguous"`
  - `"delivered"`
  - `"needs_manual_reconciliation"`
  - `"failed_permanent"`
- `TemplateId`: `"checklist" | "breakdown" | "headline"`
- `RunnerErrorCode`:
  - `"auth_expired"` (triggers `Account Quarantine`)
  - `"captcha_required"` (triggers `Account Quarantine`)
  - `"account_risk"` (triggers `Account Quarantine`)
  - `"transient_network"` (retryable with exponential backoff + jitter)
  - `"submit_ambiguous"` (transitions to `ambiguous`, requires `Delivery Reconciliation`)
  - `"selector_broken"` (fails delivery / canary probe and alerts operator)
  - `"invalid_input"` (permanent failure)

### Canonical Asset JSON Schema (Structured Output from `canonical_writer`)

```json
{
  "core_angle": "string (10..200 chars)",
  "headline": "string (4..40 chars)",
  "key_points": ["string (3..8 items)"],
  "body_outline": "string",
  "suggested_hashtags": ["string (3..10 items)"],
  "target_card_count": 4
}
```

### Account Variant JSON Schema (Structured Output from `variant_adapter`)

```json
{
  "title": "string (<= 20 chars for Xiaohongshu)",
  "body": "string (<= 1000 chars for Xiaohongshu)",
  "hashtags": ["string (1..10 items)"],
  "template_id": "checklist | breakdown | headline",
  "cards": [
    {
      "kind": "cover | body",
      "heading": "string",
      "bullets": ["string"],
      "body": "string",
      "footer": "string"
    }
  ]
}
```

## 2. Thin Runner Contract A: Python Xiaohongshu Browser Runner

Invocation: command reads one UTF-8 JSON object from `stdin` and writes one UTF-8 JSON object to `stdout`. Exit code `0` for every structured response (including structured domain errors).

### Request

```json
{
  "operation": "verify_session | upload_and_save_draft | reconcile_draft | open_interactive_session",
  "account_id": "uuid",
  "platform": "xiaohongshu",
  "engine": "camoufox | playwright",
  "transport": "dom | hybrid_fetch",
  "base_url": "https://creator.xiaohongshu.com",
  "proxy": {
    "scheme": "http | socks5",
    "host": "127.0.0.1",
    "port": 8080,
    "username": "optional",
    "password": "optional"
  },
  "storage_state": {},
  "payload": {
    "idempotency_key": "acct_<id>:rend_<id>:v<n>",
    "title": "string",
    "body": "string",
    "hashtags": ["tag1"],
    "image_paths": ["/abs/path/01.png"],
    "ai_disclosure_enabled": true
  }
}
```

Notes:
- `proxy` is `null` ONLY for an account explicitly flagged `dev_direct`.
- `storage_state` is `null` during initial `open_interactive_session`.
- `payload` is required for `upload_and_save_draft` and `reconcile_draft` (where `idempotency_key` and `title` identify the target draft).

### Response

```json
{
  "ok": true,
  "updated_storage_state": {},
  "remote_draft_id": "xhs_draft_123",
  "reconcile_status": "found | absent | indeterminate",
  "canary_checks": {
    "session_valid": true,
    "dom_selectors_ok": true,
    "api_reachable": true,
    "details": "string"
  },
  "error": {
    "code": "auth_expired | captcha_required | account_risk | transient_network | submit_ambiguous | selector_broken | invalid_input",
    "message": "string",
    "screenshot_path": "optional"
  }
}
```

## 3. Thin Runner Contract B: TypeScript Card Renderer

Invocation: command reads one UTF-8 JSON object from `stdin` and writes one UTF-8 JSON object to `stdout`.

### Request

```json
{
  "rendition_id": "uuid",
  "platform": "xiaohongshu",
  "template_id": "checklist | breakdown | headline",
  "persona_style": {
    "primary_color": "#1F2937",
    "accent_color": "#E11D48",
    "background_color": "#FFFDF9",
    "badge_text": "string"
  },
  "cards": [
    {
      "kind": "cover | body",
      "heading": "string",
      "bullets": ["string"],
      "body": "string",
      "footer": "string",
      "image_path": "optional absolute path to raw photo or text-free illustration"
    }
  ],
  "output_dir": "/abs/path/to/output"
}
```

### Response

```json
{
  "ok": true,
  "render_duration_ms": 185,
  "rendered_files": [
    {
      "index": 0,
      "path": "/abs/path/to/output/card-01.png",
      "width": 1080,
      "height": 1440,
      "bytes": 142310,
      "sha256": "hex",
      "safe_zone_ok": true,
      "overflow_detected": false
    }
  ],
  "error": null
}
```

Xiaohongshu 3:4 Safe Zone Invariant (1080x1440 canvas):
- Top safe margin: `>= 110px` (status bar & navigation chrome)
- Bottom safe margin: `>= 220px` (caption & indicator dots)
- Right safe margin: `>= 120px` (like/collect/comment action rail)
- Left safe margin: `>= 64px`
All text containers must render strictly inside `[left: 64, top: 110, right: 960, bottom: 1220]`.

## 4. Rust Core HTTP API (`/api/v1`)

All endpoints return JSON. Errors use `{ "code": "string", "message": "string" }` with standard HTTP status codes (`400`, `404`, `409`, `422`, `500`).

### Health & Settings
- `GET /api/v1/health` -> `{ "status": "ok", "version": "0.1.0" }`
- `GET /api/v1/compliance-rules` -> `{ "rules": ProhibitedRule[] }`
- `PUT /api/v1/compliance-rules` -> replaces local prohibited-term / regex ruleset

### Personas
- `GET /api/v1/personas`
- `POST /api/v1/personas` -> `{ name, topic_positioning, tone_of_voice, default_template_id, style_config }`
- `PATCH /api/v1/personas/{id}`

### Proxy Endpoints
- `GET /api/v1/proxies` (never returns raw password; returns `has_credentials: bool`)
- `POST /api/v1/proxies` -> `{ label, scheme, host, port, username?, password? }`
- `DELETE /api/v1/proxies/{id}` (rejected with `409` if bound to an active `ChannelAccount`)

### Channel Accounts & Quarantine / Canary
- `GET /api/v1/accounts`
- `POST /api/v1/accounts` -> `{ persona_id, platform, display_name, proxy_endpoint_id?, is_dev_direct? }` (enforces exclusive proxy & single `dev_direct` rule with `409`)
- `POST /api/v1/accounts/{id}/session/login` -> opens interactive login via browser runner and stores encrypted `storage_state`
- `POST /api/v1/accounts/{id}/quarantine/resolve` -> resumes a `quarantined` account after operator takeover (optionally re-verifying session)
- `POST /api/v1/accounts/{id}/canary` -> runs an immediate read-only `CanaryProbe`

### Briefs, Variants & Human Review Gate
- `GET /api/v1/briefs`
- `POST /api/v1/briefs` -> `{ title, topic_instruction, reference_text?, raw_image_paths?, target_account_ids, require_canonical_review? }`
- `GET /api/v1/briefs/{id}` -> full brief + `CanonicalAsset` + all `AccountVariant`s + `PlatformRendition`s + gate reports
- `POST /api/v1/briefs/{id}/canonical/approve` -> `{ canonical_asset? }` (resumes optional master review)
- `GET /api/v1/review-queue` -> list of `AccountVariant`s in `human_review_pending` with rendered card image URLs (`/api/v1/media/{rendition_id}/{filename}`), `ComplianceGateReport`, and `DeduplicationGateReport`
- `PATCH /api/v1/variants/{id}` -> inline edit (`title`, `body`, `hashtags`, `template_id`, `cards`, `ai_disclosure_enabled`), triggers immediate re-render + compliance/dedup re-check
- `POST /api/v1/variants/{id}/approve` -> `{ scheduled_after? }` (enqueues jittered `DraftDelivery`)
- `POST /api/v1/variants/{id}/reject` -> `{ reason? }`

### Draft Deliveries, Reconciliation & Audit
- `GET /api/v1/deliveries` -> list of `DraftDelivery` records with status, `idempotency_key`, `remote_draft_id`, `attempt_count`, `last_error`, `scheduled_at`
- `POST /api/v1/deliveries/{id}/reconcile` -> manually triggers `DeliveryReconciliation` or operator resolution for `needs_manual_reconciliation`
- `POST /api/v1/scheduler/tick` -> deterministic tick trigger (used by background worker loop and integration tests)
- `GET /api/v1/audit-events` -> chronological execution, quarantine, canary, and webhook audit log
- `GET /api/v1/media/{rendition_id}/{filename}` -> serves rendered 3:4 PNG preview to local Web console
