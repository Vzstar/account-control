from __future__ import annotations

import json
import threading
import time
from dataclasses import dataclass, field
from http.cookies import SimpleCookie
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from typing import Any
from urllib.parse import urlparse


VALID_SESSION_TOKEN = "xhs_valid_session_token_v1"


@dataclass
class MockServerConfig:
    mode: str = "normal"
    # Modes:
    # - normal
    # - auth_expired
    # - captcha_required
    # - account_risk
    # - selector_broken
    # - submit_drop
    # - submit_timeout
    # - reconcile_500
    save_before_drop: bool = True
    submit_delay_sec: float = 0.0
    interactive_auto_login_ms: int | None = None


@dataclass
class MockXhsState:
    config: MockServerConfig = field(default_factory=MockServerConfig)
    drafts: list[dict[str, Any]] = field(default_factory=list)
    uploads: list[dict[str, Any]] = field(default_factory=list)
    request_log: list[dict[str, Any]] = field(default_factory=list)
    _draft_seq: int = 0
    _upload_seq: int = 0
    _lock: threading.Lock = field(default_factory=threading.Lock)

    def next_draft_id(self) -> str:
        with self._lock:
            self._draft_seq += 1
            return f"xhs_draft_{self._draft_seq:04d}"

    def next_file_id(self) -> str:
        with self._lock:
            self._upload_seq += 1
            return f"xhs_img_{self._upload_seq:04d}"

    def save_draft(self, record: dict[str, Any]) -> str:
        draft_id = self.next_draft_id()
        entry = {"draft_id": draft_id, **record}
        with self._lock:
            self.drafts.append(entry)
        return draft_id

    def record_upload(self, item: dict[str, Any]) -> str:
        file_id = self.next_file_id()
        entry = {"file_id": file_id, **item}
        with self._lock:
            self.uploads.append(entry)
        return file_id

    def reset(self, config: MockServerConfig | None = None) -> None:
        with self._lock:
            self.config = config or MockServerConfig()
            self.drafts.clear()
            self.uploads.clear()
            self.request_log.clear()
            self._draft_seq = 0
            self._upload_seq = 0


def make_valid_storage_state(base_url: str) -> dict[str, Any]:
    parsed = urlparse(base_url)
    host = parsed.hostname or "127.0.0.1"
    return {
        "cookies": [
            {
                "name": "xhs_session",
                "value": VALID_SESSION_TOKEN,
                "domain": host,
                "path": "/",
                "httpOnly": False,
                "secure": False,
                "sameSite": "Lax",
            }
        ],
        "origins": [],
    }


def _publish_html(*, broken_selectors: bool) -> str:
    if broken_selectors:
        return """<!doctype html>
<html lang="zh-CN">
<head><meta charset="utf-8"><title>小红书创作服务平台 - 发布</title></head>
<body>
  <main>
    <h1>新版发布页（DOM 结构已变更）</h1>
    <div id="refactored-editor-v9">Legacy inputs removed</div>
  </main>
</body>
</html>"""

    return """<!doctype html>
<html lang="zh-CN">
<head><meta charset="utf-8"><title>小红书创作服务平台 - 图文发布</title></head>
<body>
  <main>
    <h1>图文草稿编辑器</h1>
    <input data-testid="xhs-image-upload" type="file" accept="image/*" multiple />
    <div id="upload-list"></div>
    <input data-testid="xhs-title-input" placeholder="填写标题会有更多赞哦" />
    <textarea data-testid="xhs-body-editor" name="body" placeholder="输入正文"></textarea>
    <input data-testid="xhs-hashtag-input" placeholder="话题标签" />
    <label>
      <input data-testid="xhs-ai-disclosure" type="checkbox" />
      <span>内容由 AI 辅助生成声明</span>
    </label>
    <input data-testid="xhs-idempotency-key" type="hidden" value="" />
    <button data-testid="xhs-save-draft-btn" type="button">暂存离开</button>
    <div id="draft-result"></div>
  </main>
  <script>
    const uploadedFileIds = [];
    const uploadInput = document.querySelector('[data-testid="xhs-image-upload"]');
    const uploadList = document.getElementById('upload-list');

    uploadInput.addEventListener('change', async (e) => {
      uploadList.innerHTML = '';
      uploadedFileIds.length = 0;
      for (const file of e.target.files) {
        const resp = await fetch('/api/galaxy/creator/media/upload', {
          method: 'POST',
          credentials: 'include',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify({ filename: file.name, size: file.size }),
        });
        const data = await resp.json();
        uploadedFileIds.push(data.data.file_id);
        const item = document.createElement('div');
        item.setAttribute('data-testid', 'uploaded-image-item');
        item.textContent = file.name;
        uploadList.appendChild(item);
      }
    });

    document.querySelector('[data-testid="xhs-save-draft-btn"]').addEventListener('click', async () => {
      const title = document.querySelector('[data-testid="xhs-title-input"]').value;
      const body = document.querySelector('[data-testid="xhs-body-editor"]').value;
      const rawTags = document.querySelector('[data-testid="xhs-hashtag-input"]').value.trim();
      const hashtags = rawTags ? rawTags.split(/\\s+/) : [];
      const aiDisclosure = document.querySelector('[data-testid="xhs-ai-disclosure"]').checked;
      const idempotencyKey = document.querySelector('[data-testid="xhs-idempotency-key"]').value;

      const resp = await fetch('/api/galaxy/creator/note/draft', {
        method: 'POST',
        credentials: 'include',
        headers: {
          'Content-Type': 'application/json',
          ...(idempotencyKey ? { 'X-Idempotency-Key': idempotencyKey } : {}),
        },
        body: JSON.stringify({
          idempotency_key: idempotencyKey,
          title,
          body,
          hashtags,
          image_file_ids: uploadedFileIds,
          ai_disclosure_enabled: aiDisclosure,
          save_as_draft: true,
        }),
      });
      const data = await resp.json();
      if (data && data.data && data.data.draft_id) {
        const el = document.createElement('div');
        el.setAttribute('data-testid', 'xhs-draft-saved-id');
        el.textContent = data.data.draft_id;
        document.getElementById('draft-result').appendChild(el);
      }
    });
  </script>
</body>
</html>"""


def _login_html(auto_login_ms: int | None) -> str:
    auto_script = ""
    if auto_login_ms is not None:
        auto_script = f"""
  <script>
    setTimeout(async () => {{
      await fetch('/api/galaxy/login/confirm', {{ method: 'POST', credentials: 'include' }});
      window.location.href = '/new/home';
    }}, {auto_login_ms});
  </script>
"""
    return f"""<!doctype html>
<html lang="zh-CN">
<head><meta charset="utf-8"><title>小红书创作者登录</title></head>
<body>
  <div data-testid="xhs-login-form" class="login-box">
    <h1>扫码登录小红书创作服务平台</h1>
    <button id="mock-login-btn" type="button">模拟登录</button>
  </div>
  <script>
    document.getElementById('mock-login-btn').addEventListener('click', async () => {{
      await fetch('/api/galaxy/login/confirm', {{ method: 'POST', credentials: 'include' }});
      window.location.href = '/new/home';
    }});
  </script>
  {auto_script}
</body>
</html>"""


def _captcha_html() -> str:
    return """<!doctype html>
<html lang="zh-CN">
<head><meta charset="utf-8"><title>安全验证</title></head>
<body>
  <div data-testid="xhs-captcha-challenge" class="captcha-container">
    <h1>请完成安全验证（滑块验证）</h1>
  </div>
</body>
</html>"""


def _risk_html() -> str:
    return """<!doctype html>
<html lang="zh-CN">
<head><meta charset="utf-8"><title>账号安全提示</title></head>
<body>
  <div data-testid="xhs-account-risk" class="account-risk-banner">
    <h1>账号异常，当前账号已被限制发布</h1>
  </div>
</body>
</html>"""


def _home_html() -> str:
    return """<!doctype html>
<html lang="zh-CN">
<head><meta charset="utf-8"><title>小红书创作服务平台 - 首页</title></head>
<body>
  <main data-testid="xhs-creator-home"><h1>创作者首页</h1></main>
</body>
</html>"""


def _draft_box_html(drafts: list[dict[str, Any]]) -> str:
    items = "\n".join(
        f'<div data-testid="xhs-draft-item" '
        f'data-draft-id="{d["draft_id"]}" '
        f'data-idempotency-key="{d.get("idempotency_key", "")}">{d.get("title", "")}</div>'
        for d in drafts
    )
    return f"""<!doctype html>
<html lang="zh-CN">
<head><meta charset="utf-8"><title>草稿箱</title></head>
<body>
  <section class="note-manager-list">{items}</section>
</body>
</html>"""


class MockXhsCreatorServer:
    def __init__(self, config: MockServerConfig | None = None) -> None:
        self.state = MockXhsState(config=config or MockServerConfig())
        state = self.state

        class Handler(BaseHTTPRequestHandler):
            protocol_version = "HTTP/1.1"

            def log_message(self, format: str, *args: Any) -> None:
                return

            def _is_authenticated(self) -> bool:
                if state.config.mode == "auth_expired":
                    return False
                raw_cookie = self.headers.get("Cookie", "")
                cookie = SimpleCookie()
                cookie.load(raw_cookie)
                morsel = cookie.get("xhs_session")
                return morsel is not None and morsel.value == VALID_SESSION_TOKEN

            def _read_json_body(self) -> dict[str, Any]:
                length = int(self.headers.get("Content-Length", "0") or "0")
                raw = self.rfile.read(length) if length > 0 else b""
                if not raw:
                    return {}
                return json.loads(raw.decode("utf-8"))

            def _send_bytes(
                self,
                status: int,
                body: bytes,
                content_type: str,
                extra_headers: dict[str, str] | None = None,
            ) -> None:
                self.send_response(status)
                self.send_header("Content-Type", content_type)
                self.send_header("Content-Length", str(len(body)))
                if extra_headers:
                    for key, value in extra_headers.items():
                        self.send_header(key, value)
                self.end_headers()
                self.wfile.write(body)

            def _send_html(
                self, status: int, html: str, extra_headers: dict[str, str] | None = None
            ) -> None:
                self._send_bytes(status, html.encode("utf-8"), "text/html; charset=utf-8", extra_headers)

            def _send_json(
                self, status: int, payload: dict[str, Any], extra_headers: dict[str, str] | None = None
            ) -> None:
                raw = json.dumps(payload, ensure_ascii=False).encode("utf-8")
                self._send_bytes(
                    status, raw, "application/json; charset=utf-8", extra_headers
                )

            def do_GET(self) -> None:
                parsed = urlparse(self.path)
                path = parsed.path
                state.request_log.append({"method": "GET", "path": path})

                if path == "/login":
                    self._send_html(200, _login_html(state.config.interactive_auto_login_ms))
                    return

                if path == "/api/galaxy/user/info":
                    if state.config.mode == "captcha_required":
                        self._send_json(
                            461,
                            {"code": 300011, "error_code": "captcha_required", "msg": "安全验证"},
                        )
                        return
                    if state.config.mode == "account_risk":
                        self._send_json(
                            403,
                            {"code": 300012, "error_code": "account_risk", "msg": "账号异常"},
                        )
                        return
                    if not self._is_authenticated():
                        self._send_json(
                            401,
                            {"code": -100, "error_code": "auth_expired", "msg": "登录已过期"},
                        )
                        return
                    self._send_json(
                        200,
                        {"code": 0, "success": True, "data": {"user_id": "xhs_creator_001"}},
                        extra_headers={
                            "Set-Cookie": "xhs_session_refreshed=1; Path=/",
                        },
                    )
                    return

                if path == "/api/galaxy/creator/note/drafts":
                    if state.config.mode == "reconcile_500":
                        self._send_json(500, {"code": 500, "msg": "internal server error"})
                        return
                    if state.config.mode == "captcha_required":
                        self._send_json(
                            461,
                            {"code": 300011, "error_code": "captcha_required", "msg": "安全验证"},
                        )
                        return
                    if not self._is_authenticated():
                        self._send_json(
                            401,
                            {"code": -100, "error_code": "auth_expired", "msg": "登录已过期"},
                        )
                        return
                    self._send_json(
                        200,
                        {"code": 0, "success": True, "data": {"drafts": list(state.drafts)}},
                    )
                    return

                if state.config.mode == "captcha_required":
                    self._send_html(200, _captcha_html())
                    return

                if state.config.mode == "account_risk":
                    self._send_html(200, _risk_html())
                    return

                if not self._is_authenticated():
                    self.send_response(302)
                    self.send_header("Location", "/login")
                    self.send_header("Content-Length", "0")
                    self.end_headers()
                    return

                if path == "/publish/publish":
                    self._send_html(
                        200,
                        _publish_html(broken_selectors=(state.config.mode == "selector_broken")),
                    )
                    return

                if path == "/new/note-manager":
                    self._send_html(200, _draft_box_html(list(state.drafts)))
                    return

                if path in ("/new/home", "/"):
                    self._send_html(200, _home_html())
                    return

                self._send_json(404, {"code": 404, "msg": "not found"})

            def do_POST(self) -> None:
                parsed = urlparse(self.path)
                path = parsed.path
                body = self._read_json_body()
                state.request_log.append(
                    {
                        "method": "POST",
                        "path": path,
                        "idempotency_header": self.headers.get("X-Idempotency-Key"),
                    }
                )

                if path == "/api/galaxy/login/confirm":
                    self._send_json(
                        200,
                        {"code": 0, "success": True},
                        extra_headers={
                            "Set-Cookie": f"xhs_session={VALID_SESSION_TOKEN}; Path=/",
                        },
                    )
                    return

                if not self._is_authenticated():
                    self._send_json(
                        401,
                        {"code": -100, "error_code": "auth_expired", "msg": "登录已过期"},
                    )
                    return

                if path == "/api/galaxy/creator/media/upload":
                    file_id = state.record_upload(
                        {
                            "filename": body.get("filename"),
                            "mime_type": body.get("mime_type"),
                            "has_content": bool(body.get("content_base64") or body.get("size")),
                        }
                    )
                    self._send_json(
                        200,
                        {"code": 0, "success": True, "data": {"file_id": file_id}},
                    )
                    return

                if path == "/api/galaxy/creator/note/draft":
                    idem_key = body.get("idempotency_key") or self.headers.get("X-Idempotency-Key") or ""
                    record = {
                        "idempotency_key": idem_key,
                        "title": body.get("title", ""),
                        "body": body.get("body", ""),
                        "hashtags": body.get("hashtags", []),
                        "image_file_ids": body.get("image_file_ids", []),
                        "ai_disclosure_enabled": bool(body.get("ai_disclosure_enabled", False)),
                        "save_as_draft": bool(body.get("save_as_draft", True)),
                    }

                    if state.config.mode == "submit_drop":
                        if state.config.save_before_drop:
                            state.save_draft(record)
                        # Abruptly drop connection mid-submit without sending HTTP response.
                        self.close_connection = True
                        try:
                            self.connection.shutdown(2)
                        except OSError:
                            pass
                        self.connection.close()
                        return

                    if state.config.mode == "submit_timeout":
                        if state.config.save_before_drop:
                            state.save_draft(record)
                        time.sleep(state.config.submit_delay_sec or 3.0)
                        try:
                            self._send_json(200, {"code": 0, "data": {"draft_id": "late_draft"}})
                        except OSError:
                            pass
                        return

                    draft_id = state.save_draft(record)
                    self._send_json(
                        200,
                        {"code": 0, "success": True, "data": {"draft_id": draft_id}},
                        extra_headers={
                            "Set-Cookie": f"xhs_last_draft={draft_id}; Path=/",
                        },
                    )
                    return

                self._send_json(404, {"code": 404, "msg": "not found"})

        self._server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self._thread = threading.Thread(target=self._server.serve_forever, daemon=True)

    @property
    def base_url(self) -> str:
        host, port = self._server.server_address
        return f"http://{host}:{port}"

    def start(self) -> MockXhsCreatorServer:
        self._thread.start()
        return self

    def stop(self) -> None:
        self._server.shutdown()
        self._server.server_close()
        self._thread.join(timeout=3.0)

    def __enter__(self) -> MockXhsCreatorServer:
        return self.start()

    def __exit__(self, *args: Any) -> None:
        self.stop()
