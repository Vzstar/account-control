# Accounts, isolation, and EnvironmentPreflight

Accounts and isolation lets an operator create Persona profiles, register Xiaohongshu Channel Accounts across built-in Chrome/Edge (`dev_direct` or exclusive static proxy) or external antidetect browsers (AdsPower / BitBrowser), and run real two-tier `EnvironmentPreflight` checks via the unified sidecar.

## Sub-features

- `persona-create` creates a reusable Persona with niche, tone, default 3:4 template, and brand palette.
- `account-create-dev-direct` registers a `builtin_browser` account marked `dev_direct` without a proxy.
- `account-create-external` registers an AdsPower or BitBrowser account bound to a unique `external_profile_id`.
- `account-preflight` executes the unified Node/TS sidecar browser probe, stores the report, and renders expandable hard-blocker and soft-warning items.
- `account-dev-direct-singleton` rejects creating a second `dev_direct` account across the workspace.

## How to get to it (user POV)

- Click `账号与隔离` in the left navigation rail (also the default landing view).
- Switch among the sub-tabs `渠道账号`, `人设档案`, and `代理节点`.

## Driving it with verify-ctl

Preconditions:

- `verify-ctl.mjs doctor --state "<state_path>"` reports `"ok": true`.
- System Chrome or Edge is installed for real `EnvironmentPreflight`.

- **Create persona.** Click `人设档案` (`role: "button", name: "人设档案"`). Fill `#p-name` (`label: "人设名称"`) with `效率实验室`, `#p-topic` (`label: "选题定位"`) with `效率工具与通勤清单实测`, `#p-tone` (`label: "语气风格"`) with `冷静克制、步骤清晰`, and click `创建人设` (`role: "button", name: "创建人设"`). The persona `效率实验室` appears in the right-hand table.
- **Register built-in dev_direct account.** Click `渠道账号` (`role: "button", name: "渠道账号"`). Select persona `效率实验室` in `#acct-persona`, fill `#acct-name` (`placeholder: "例如：效率实验笔记-01"`) with `效率实验室笔记-01`, keep `#acct-backend` on `builtin_browser`, check the `dev_direct` checkbox (`selector: "input[type='checkbox']"`), and click `登记账号` (`role: "button", name: "登记账号"`). The toast confirms account registration and `效率实验室笔记-01` appears in the account table with badges `内置浏览器` and `本地直连`.
- **Run real EnvironmentPreflight.** Click `环境预检` (`role: "button", name: "环境预检"`) on the `效率实验室笔记-01` row. Wait up to 30 seconds for the button text to leave `预检中...` and for preflight status (`预检通过` or `预检告警`) to appear.
- **Inspect expandable preflight report.** Click `详情` (`text: "详情"`) on the row. Verify `环境预检报告详情 · 效率实验室笔记-01` expands and lists check rows including `WebDriver 自动化标志` and `WebRTC 真实 IP 防泄漏`.
- **Confirm persistence.** Run `api_assert` on `/api/v1/accounts` asserting `expected_status: 200` and `contains_text: "效率实验室笔记-01"`.
- **Proof.** Capture `screenshot` (`accounts-preflight.png`), `aria_snapshot` (`accounts-preflight.aria.txt`), `api-accounts.json`, and `server.log`.

## Gotchas

- Creating a channel account fails if no Persona exists yet; always create at least one Persona first.
- Only one `dev_direct` account is allowed globally; additional `builtin_browser` accounts require creating an exclusive proxy under `代理节点` first.
- In air-gapped or proxy-blocked test environments, the default egress probe (`https://ipinfo.io/json`) may fail `proxy_connectivity` and report `fail` rather than `pass`. Configure a reachable local probe URL in `系统设置` (`#env-probe-url`) if testing offline.
- `扫码登录` and `探针巡检` require a real Xiaohongshu test account and mobile QR scan; report them as skipped external steps unless live test credentials are provided.
