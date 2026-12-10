# System settings, BYOK AI, and AdapterPack

System settings lets an operator configure OpenAI-compatible AI credentials in Simple or Advanced mode, test connectivity without overwriting saved settings, persist encrypted API keys, configure external antidetect API URLs, and inspect the Ed25519-signed Xiaohongshu AdapterPack.

## Sub-features

- `settings-ai-test` probes the candidate Base URL, model, and API key against `/chat/completions` and reports latency in ms.
- `settings-ai-save` encrypts and persists the BYOK AI config, clears the sidebar `待配置 AI` warning badge, and masks the stored key.
- `settings-env-save` persists AdsPower, BitBrowser, browser executable override, and preflight egress probe URLs.
- `settings-adapter-pack-view` displays the active compiled-in signed AdapterPack (`v1.0.0`), signature status, and rollback/update controls.

## How to get to it (user POV)

- Click `系统设置` in the left navigation rail (`nav[aria-label="主工作区导航"]`).
- When AI is unconfigured, click `前往系统设置` inside the amber warning banner on `选题工作台`.

## Driving it with verify-ctl

Preconditions:

- `verify-ctl.mjs doctor --state "<state_path>"` reports `"ok": true`.
- Instance was launched with the local mock AI server (`{{MOCK_AI_BASE_URL}}` available) or a real OpenAI-compatible endpoint.

- **Open settings.** Click `系统设置` (`role: "button", name: "系统设置"`). The page heading reads `系统设置` and the `简易模式` / `高级模式` toggle is visible.
- **Enter BYOK credentials.** Fill `#ai-simple-base` (`label: "OpenAI 兼容接口地址（Base URL）"`) with `{{MOCK_AI_BASE_URL}}`, `#ai-simple-model` (`label: "默认对话 / 策划模型（Default Model）"`) with `gpt-4o-mini`, and `#ai-simple-key` (`selector: "#ai-simple-key"`) with `sk-verify-secret-987654321`. Leave `#ai-simple-emb` empty to verify optional embedding behavior.
- **Test connectivity.** Click `测试连接` (`role: "button", name: "测试连接"`). A green status banner containing `连接测试通过` and latency in `ms` appears.
- **Save settings.** Click `保存设置` (`role: "button", name: "保存设置"`). A toast reads `系统设置已保存（密钥已加密存储）。`, the sidebar `待配置 AI` badge disappears, and the API key input clears.
- **Verify AdapterPack panel.** Confirm visible text `平台规则包（Adapter Pack）热更新与回滚` and active version `1.0.0`.
- **Confirm persistence and redaction.** Run `reload`, re-open `系统设置`, and execute `api_assert` on `/api/v1/settings` asserting `expected_status: 200` and `contains_text: "\"ai_configured\":true"`. Confirm the raw secret `sk-verify-secret-987654321` never appears in the API JSON or DOM.
- **Proof.** Capture `screenshot` (`settings-saved.png`) and `aria_snapshot` (`settings-saved.aria.txt`), plus `api-settings.json` and `server.log`.

## Gotchas

- `测试连接` tests the candidate form fields without saving; always click `保存设置` afterward before testing downstream brief generation.
- Leaving the key blank preserves it for the same provider base URL. When changing providers, enter the new provider's key to test or save its credentials. To remove the current key explicitly, check `保存时清除已保存的简易模式 API Key`.
- Environment variables (`AI_CANONICAL_*`, `AI_VARIANT_*`, `AI_EMBEDDING_*`) take precedence over SQLite BYOK settings and show an override notice banner.
- The `一键回滚至上一稳定版本` button is disabled while running on the built-in `v1.0.0` baseline with no prior imported pack.
