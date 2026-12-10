# Brief studio, canonical review, and variant dispatch

Brief studio lets an operator submit a structured content brief for selected accounts, optionally pause after generating the Canonical Asset for human review and editing, and dispatch per-account variants through compliance, deduplication (with automatic local n-gram fallback when `/embeddings` returns 404), and 3:4 card rendering.

## Sub-features

- `brief-submit-paused` generates a Canonical Asset and pauses in `待母稿审核` when the pause checkbox is checked.
- `brief-canonical-edit` lets the operator edit canonical headline, angle, key points, outline, and hashtags before dispatch.
- `brief-dispatch-variants` calls `POST /api/v1/briefs/{id}/canonical/approve`, generates AccountVariants, falls back to local 4096-dim char n-gram vectors on `/embeddings` 404, renders 1080x1440 PNG cards, and enqueues them for human review.

## How to get to it (user POV)

- Click `选题工作台` in the left navigation rail.

## Driving it with verify-ctl

Preconditions:

- `verify-ctl.mjs doctor --state "<state_path>"` reports `"ok": true`.
- BYOK AI settings are configured and saved (pointing to `{{MOCK_AI_BASE_URL}}` with `--mock-embedding 404` or a real provider).
- At least one Channel Account exists (`效率实验室笔记-01`).

- **Open brief studio.** Click `选题工作台` (`role: "button", name: "选题工作台"`). The heading reads `选题工作台` and `效率实验室笔记-01` appears under target accounts.
- **Fill brief form.** Fill `#brief-title` (`label: "选题标题"`) with `冬季通行效率工作清单` and `#brief-topic` (`label: "创作指令"`) with `对比地铁、电动车、公交与自驾的冬季门到门效率`. Select the `效率实验室笔记-01` checkbox, ensure `生成母稿后暂停，等待人工审核确认再派发变体` is checked, and click the submit button (`selector: "form button[type='submit']"`).
- **Verify canonical pause.** Wait for `待母稿审核` and `通过母稿并派发变体` to appear in the brief detail panel. Verify `#ca-headline` is populated with the generated headline.
- **Approve canonical and dispatch variants.** Click `通过母稿并派发变体` (`role: "button", name: "通过母稿并派发变体"`). Wait for toast `母稿已审核通过，正在向目标账号派发变体。` and verify the variant table lists a rendered variant with `合规：通过` and `去重：通过`.
- **Confirm persistence and fallback log.** Run `api_assert` on `/api/v1/review-queue` asserting `expected_status: 200` and `contains_text: "冬季通勤提效清单"`. When using `--mock-embedding 404`, confirm `server.log` contains `falling back to local char n-gram embedding`.
- **Proof.** Capture `screenshot` (`brief-dispatched.png`), `aria_snapshot` (`brief-dispatched.aria.txt`), `api-review-queue.json`, and `server.log`.

## Gotchas

- If AI is not configured, `选题工作台` displays an amber banner with `前往系统设置`; submitting without AI settings fails.
- Variant dispatch invokes the real `sidecar.cjs card-render` subprocess; offline Noto Sans SC or system CJK static `.otf`/`.ttf` fonts must be available or card rendering fails with `MissingCjkFontError`.
- In the default mock AI run (`--mock-embedding 404`), `/v1/embeddings` intentionally returns HTTP `404 not_found_error` to prove chat-only providers do not break variant dispatch.
- A provider switch or fallback must still detect duplicate copy from an earlier rendition. When the stored vectors cannot be compared, the text gate compares both texts with the same local algorithm.
