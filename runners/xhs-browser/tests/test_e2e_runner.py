from __future__ import annotations

import base64
import json
import subprocess
import sys
import uuid
from pathlib import Path
from typing import Any

import pytest

from tests.mock_xhs_server import (
    MockServerConfig,
    MockXhsCreatorServer,
    make_valid_storage_state,
)
from xhs_browser_runner.contracts import RunnerResponse

# Minimal valid 1x1 PNG bytes
_TINY_PNG_B64 = (
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk"
    "+A8AAQUBAScY42YAAAAASUVORK5CYII="
)


@pytest.fixture()
def sample_images(tmp_path: Path) -> list[str]:
    paths: list[str] = []
    for idx in range(1, 3):
        p = tmp_path / f"card-0{idx}.png"
        p.write_bytes(base64.b64decode(_TINY_PNG_B64))
        paths.append(str(p))
    return paths


@pytest.fixture()
def mock_server() -> MockXhsCreatorServer:
    with MockXhsCreatorServer() as server:
        yield server


def _invoke_runner_stdio(
    request_payload: dict[str, Any],
    *,
    use_module_entrypoint: bool = False,
) -> RunnerResponse:
    cmd = (
        [sys.executable, "-m", "xhs_browser_runner"]
        if use_module_entrypoint
        else ["uv", "run", "xhs-browser-runner"]
    )
    proc = subprocess.run(
        cmd,
        input=json.dumps(request_payload, ensure_ascii=False).encode("utf-8"),
        capture_output=True,
        timeout=60,
        check=False,
    )
    assert proc.returncode == 0, (
        f"Expected exit code 0, got {proc.returncode}. "
        f"stderr={proc.stderr.decode('utf-8', errors='replace')}"
    )
    stdout_text = proc.stdout.decode("utf-8").strip()
    assert stdout_text, f"Empty stdout. stderr={proc.stderr.decode('utf-8', errors='replace')}"
    return RunnerResponse.model_validate_json(stdout_text)


def test_stdio_malformed_json_returns_structured_invalid_input_exit_zero() -> None:
    proc = subprocess.run(
        [sys.executable, "-m", "xhs_browser_runner"],
        input=b"{not valid json",
        capture_output=True,
        timeout=15,
        check=False,
    )
    assert proc.returncode == 0
    resp = RunnerResponse.model_validate_json(proc.stdout.decode("utf-8"))
    assert resp.ok is False
    assert resp.error is not None
    assert resp.error.code == "invalid_input"


def test_verify_session_passing_and_selector_broken(mock_server: MockXhsCreatorServer) -> None:
    storage_state = make_valid_storage_state(mock_server.base_url)

    # 1. Passing canary via `uv run xhs-browser-runner`
    resp = _invoke_runner_stdio(
        {
            "operation": "verify_session",
            "account_id": str(uuid.uuid4()),
            "platform": "xiaohongshu",
            "engine": "playwright",
            "transport": "dom",
            "base_url": mock_server.base_url,
            "proxy": None,
            "storage_state": storage_state,
        },
        use_module_entrypoint=False,
    )
    assert resp.ok is True
    assert resp.error is None
    assert resp.canary_checks is not None
    assert resp.canary_checks.session_valid is True
    assert resp.canary_checks.dom_selectors_ok is True
    assert resp.canary_checks.api_reachable is True
    assert resp.updated_storage_state is not None
    cookie_names = {c["name"] for c in resp.updated_storage_state.get("cookies", [])}
    assert "xhs_session_refreshed" in cookie_names

    # 2. Broken DOM selector -> selector_broken
    mock_server.state.reset(MockServerConfig(mode="selector_broken"))
    broken = _invoke_runner_stdio(
        {
            "operation": "verify_session",
            "account_id": str(uuid.uuid4()),
            "platform": "xiaohongshu",
            "engine": "playwright",
            "transport": "dom",
            "base_url": mock_server.base_url,
            "proxy": None,
            "storage_state": storage_state,
        },
        use_module_entrypoint=True,
    )
    assert broken.ok is False
    assert broken.error is not None
    assert broken.error.code == "selector_broken"
    assert broken.canary_checks is not None
    assert broken.canary_checks.session_valid is True
    assert broken.canary_checks.dom_selectors_ok is False
    assert broken.canary_checks.api_reachable is True


@pytest.mark.parametrize("transport", ["dom", "hybrid_fetch"])
def test_upload_and_save_draft_both_transports(
    mock_server: MockXhsCreatorServer,
    sample_images: list[str],
    transport: str,
) -> None:
    storage_state = make_valid_storage_state(mock_server.base_url)
    idem_key = f"acct_1:rend_{transport}:v1"
    title = f"小红书效率清单-{transport}"

    resp = _invoke_runner_stdio(
        {
            "operation": "upload_and_save_draft",
            "account_id": str(uuid.uuid4()),
            "platform": "xiaohongshu",
            "engine": "playwright",
            "transport": transport,
            "base_url": mock_server.base_url,
            "proxy": None,
            "storage_state": storage_state,
            "payload": {
                "idempotency_key": idem_key,
                "title": title,
                "body": "这是一条真实浏览器提交的草稿正文。",
                "hashtags": ["效率工具", "AI工作流"],
                "image_paths": sample_images,
                "ai_disclosure_enabled": True,
            },
        },
        use_module_entrypoint=True,
    )

    assert resp.ok is True
    assert resp.error is None
    assert resp.remote_draft_id is not None
    assert resp.remote_draft_id.startswith("xhs_draft_")
    assert resp.updated_storage_state is not None

    # Verify external observable effect on the creator backend server
    assert len(mock_server.state.drafts) == 1
    saved = mock_server.state.drafts[0]
    assert saved["draft_id"] == resp.remote_draft_id
    assert saved["idempotency_key"] == idem_key
    assert saved["title"] == title
    assert saved["ai_disclosure_enabled"] is True
    assert saved["save_as_draft"] is True
    assert len(saved["image_file_ids"]) == len(sample_images)


def test_upload_error_classifications(
    mock_server: MockXhsCreatorServer,
    sample_images: list[str],
) -> None:
    storage_state = make_valid_storage_state(mock_server.base_url)
    base_req = {
        "operation": "upload_and_save_draft",
        "account_id": str(uuid.uuid4()),
        "platform": "xiaohongshu",
        "engine": "playwright",
        "transport": "dom",
        "base_url": mock_server.base_url,
        "proxy": None,
        "storage_state": storage_state,
        "payload": {
            "idempotency_key": "acct_1:rend_err:v1",
            "title": "错误分类测试",
            "body": "正文",
            "hashtags": ["测试"],
            "image_paths": sample_images,
            "ai_disclosure_enabled": True,
        },
    }

    for mode, expected_code in (
        ("auth_expired", "auth_expired"),
        ("captcha_required", "captcha_required"),
        ("account_risk", "account_risk"),
        ("selector_broken", "selector_broken"),
    ):
        mock_server.state.reset(MockServerConfig(mode=mode))
        resp = _invoke_runner_stdio(base_req, use_module_entrypoint=True)
        assert resp.ok is False, f"mode={mode} should fail"
        assert resp.error is not None
        assert resp.error.code == expected_code, f"mode={mode} got {resp.error.code}"


@pytest.mark.parametrize("transport", ["dom", "hybrid_fetch"])
def test_mid_submit_drop_returns_submit_ambiguous_then_reconciles_found(
    mock_server: MockXhsCreatorServer,
    sample_images: list[str],
    transport: str,
) -> None:
    storage_state = make_valid_storage_state(mock_server.base_url)
    idem_key = f"acct_1:rend_drop_{transport}:v1"
    title = f"断连对账测试-{transport}"

    mock_server.state.reset(MockServerConfig(mode="submit_drop", save_before_drop=True))
    upload_resp = _invoke_runner_stdio(
        {
            "operation": "upload_and_save_draft",
            "account_id": str(uuid.uuid4()),
            "platform": "xiaohongshu",
            "engine": "playwright",
            "transport": transport,
            "base_url": mock_server.base_url,
            "proxy": None,
            "storage_state": storage_state,
            "payload": {
                "idempotency_key": idem_key,
                "title": title,
                "body": "断连后应通过远端对账恢复，严禁盲重试",
                "hashtags": ["对账"],
                "image_paths": sample_images,
                "ai_disclosure_enabled": True,
            },
        },
        use_module_entrypoint=True,
    )
    assert upload_resp.ok is False
    assert upload_resp.error is not None
    assert upload_resp.error.code == "submit_ambiguous"

    # Switch server back to normal (draft already persisted on remote server before drop)
    mock_server.state.config = MockServerConfig(mode="normal")
    reconcile_resp = _invoke_runner_stdio(
        {
            "operation": "reconcile_draft",
            "account_id": str(uuid.uuid4()),
            "platform": "xiaohongshu",
            "engine": "playwright",
            "transport": transport,
            "base_url": mock_server.base_url,
            "proxy": None,
            "storage_state": storage_state,
            "payload": {
                "idempotency_key": idem_key,
                "title": title,
            },
        },
        use_module_entrypoint=True,
    )
    assert reconcile_resp.ok is True
    assert reconcile_resp.reconcile_status == "found"
    assert reconcile_resp.remote_draft_id == mock_server.state.drafts[0]["draft_id"]


def test_submit_timeout_returns_submit_ambiguous(
    mock_server: MockXhsCreatorServer,
    sample_images: list[str],
) -> None:
    storage_state = make_valid_storage_state(mock_server.base_url)
    mock_server.state.reset(
        MockServerConfig(mode="submit_timeout", save_before_drop=True, submit_delay_sec=3.0)
    )
    resp = _invoke_runner_stdio(
        {
            "operation": "upload_and_save_draft",
            "account_id": str(uuid.uuid4()),
            "platform": "xiaohongshu",
            "engine": "playwright",
            "transport": "hybrid_fetch",
            "base_url": mock_server.base_url,
            "proxy": None,
            "storage_state": storage_state,
            "timeout_ms": 1200,
            "payload": {
                "idempotency_key": "acct_1:rend_timeout:v1",
                "title": "超时测试",
                "body": "正文",
                "hashtags": ["超时"],
                "image_paths": sample_images,
                "ai_disclosure_enabled": True,
            },
        },
        use_module_entrypoint=True,
    )
    assert resp.ok is False
    assert resp.error is not None
    assert resp.error.code == "submit_ambiguous"


def test_reconcile_absent_and_http_500_indeterminate(
    mock_server: MockXhsCreatorServer,
) -> None:
    storage_state = make_valid_storage_state(mock_server.base_url)

    # Absent
    absent_resp = _invoke_runner_stdio(
        {
            "operation": "reconcile_draft",
            "account_id": str(uuid.uuid4()),
            "platform": "xiaohongshu",
            "engine": "playwright",
            "transport": "dom",
            "base_url": mock_server.base_url,
            "proxy": None,
            "storage_state": storage_state,
            "payload": {
                "idempotency_key": "acct_1:missing:v1",
                "title": "不存在的草稿",
            },
        },
        use_module_entrypoint=True,
    )
    assert absent_resp.ok is True
    assert absent_resp.reconcile_status == "absent"
    assert absent_resp.remote_draft_id is None

    # HTTP 500 -> indeterminate
    mock_server.state.reset(MockServerConfig(mode="reconcile_500"))
    indet_resp = _invoke_runner_stdio(
        {
            "operation": "reconcile_draft",
            "account_id": str(uuid.uuid4()),
            "platform": "xiaohongshu",
            "engine": "playwright",
            "transport": "dom",
            "base_url": mock_server.base_url,
            "proxy": None,
            "storage_state": storage_state,
            "payload": {
                "idempotency_key": "acct_1:missing:v1",
                "title": "不存在的草稿",
            },
        },
        use_module_entrypoint=True,
    )
    assert indet_resp.ok is True
    assert indet_resp.reconcile_status == "indeterminate"
    assert indet_resp.remote_draft_id is None


def test_open_interactive_session_captures_storage_state(
    mock_server: MockXhsCreatorServer,
) -> None:
    mock_server.state.reset(MockServerConfig(mode="normal", interactive_auto_login_ms=300))
    resp = _invoke_runner_stdio(
        {
            "operation": "open_interactive_session",
            "account_id": str(uuid.uuid4()),
            "platform": "xiaohongshu",
            "engine": "playwright",
            "transport": "dom",
            "base_url": mock_server.base_url,
            "proxy": None,
            "storage_state": None,
            "timeout_ms": 8000,
            "headless": True,
        },
        use_module_entrypoint=True,
    )
    assert resp.ok is True
    assert resp.updated_storage_state is not None
    cookies = {c["name"]: c["value"] for c in resp.updated_storage_state.get("cookies", [])}
    assert cookies.get("xhs_session") == "xhs_valid_session_token_v1"


def test_proxy_parameter_is_enforced_per_invocation(
    mock_server: MockXhsCreatorServer,
) -> None:
    # Bind to an unused local port as proxy; Chromium must route through it and fail
    # with transient_network instead of bypassing proxy to reach mock_server directly.
    resp = _invoke_runner_stdio(
        {
            "operation": "verify_session",
            "account_id": str(uuid.uuid4()),
            "platform": "xiaohongshu",
            "engine": "playwright",
            "transport": "dom",
            "base_url": mock_server.base_url,
            "proxy": {
                "scheme": "http",
                "host": "127.0.0.1",
                "port": 1,
            },
            "storage_state": make_valid_storage_state(mock_server.base_url),
            "timeout_ms": 4000,
        },
        use_module_entrypoint=True,
    )
    assert resp.ok is False
    assert resp.error is not None
    assert resp.error.code == "transient_network"


def test_camoufox_engine_gracefully_handles_availability(
    mock_server: MockXhsCreatorServer,
) -> None:
    from xhs_browser_runner.engine import probe_engine_availability

    caps = probe_engine_availability("camoufox")
    resp = _invoke_runner_stdio(
        {
            "operation": "verify_session",
            "account_id": str(uuid.uuid4()),
            "platform": "xiaohongshu",
            "engine": "camoufox",
            "transport": "dom",
            "base_url": mock_server.base_url,
            "proxy": None,
            "storage_state": make_valid_storage_state(mock_server.base_url),
            "timeout_ms": 8000,
        },
        use_module_entrypoint=True,
    )
    if caps.binary_installed:
        assert resp.ok is True
    else:
        assert resp.ok is False
        assert resp.error is not None
        assert resp.error.code == "invalid_input"
        assert "camoufox" in resp.error.message.lower()
