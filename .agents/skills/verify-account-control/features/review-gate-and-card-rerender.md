# Human review gate and inline card rerender

Human review gate lets an operator inspect generated 3:4 Xiaohongshu carousel cards, verify compliance and deduplication badges, edit variant copy inline to trigger deterministic re-rendering and re-checking, and approve clean variants into the staggered draft delivery queue.

## Sub-features

- `review-preview-cards` loads rendered 1080x1440 PNG images via `/api/v1/media/{rendition_id}/{filename}` and displays compliance/dedup status badges.
- `review-inline-edit-rerender` updates title/body/template/hashtags via `PATCH /api/v1/variants/{id}`, regenerates 3:4 PNGs, and re-runs both gates.
- `review-approve-to-draft` approves a passing variant (`POST /api/v1/variants/{id}/approve`) and creates a `DraftDelivery` record.
- `review-reject` rejects an unwanted variant with an optional reason.

## How to get to it (user POV)

- Click `人工审核台` in the left navigation rail.
- From `选题工作台`, click the jump-to-review button after variants are dispatched.

## Driving it with verify-ctl

Preconditions:

- `verify-ctl.mjs doctor --state "<state_path>"` reports `"ok": true`.
- At least one AccountVariant is in `human_review_pending` (for example, produced by the `brief-canonical-and-variant-dispatch` recipe).

- **Open review gate.** Click `人工审核台` (`role: "button", name: "人工审核台"`). The pending variant appears in the queue with `合规：通过` and `去重：通过`.
- **Verify 3:4 card preview.** Confirm card `<img>` elements render with non-zero dimensions and zero HTTP 4xx/5xx responses on `/api/v1/media/*`.
- **Edit inline and re-render.** Update `#v-title` (`selector: "#v-title"`) to a valid <=20-char title such as `冬季通勤实测四步法` and click `保存并重渲染复检` (`role: "button", name: "保存并重渲染复检"`). Wait for toast `变体已保存，3:4 卡片已重新渲染并完成合规与去重门禁复检。`.
- **Approve into draft queue.** Click `放行并加入草稿队列` (`role: "button", name: "放行并加入草稿队列"`) (or select passing items and click `批量放行`). Wait for toast `已放行「冬季通勤实测四步法」，已加入错峰草稿交付队列。`.
- **Confirm persistence.** Run `api_assert` on `/api/v1/deliveries` asserting `expected_status: 200` and `contains_text: "scheduled"`.
- **Proof.** Capture `screenshot` (`review-rerendered.png`) before approval and `aria_snapshot` (`review-after-approve.aria.txt`), `api-deliveries.json`, and `server.log`.

## Gotchas

- Xiaohongshu titles are capped at 20 characters (`XHS_MAX_TITLE_CHARS`); entering >20 characters causes the compliance gate to fail (`未通过`) and blocks approval until shortened.
- Prohibited terms (such as `稳赚不赔` or `全网最低`) fail compliance even after inline editing; this is expected gate enforcement.
- Approving a variant for an unauthenticated (`pending_auth`) account creates a queued draft delivery, while actual remote upload waits for a valid session and preflight pass.
