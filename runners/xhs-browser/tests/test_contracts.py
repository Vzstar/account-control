from __future__ import annotations

import uuid

import pytest
from pydantic import ValidationError

from xhs_browser_runner.cli import parse_request_json
from xhs_browser_runner.contracts import (
    CanaryChecks,
    ReconcileStatus,
    RunnerError,
    RunnerErrorCode,
    RunnerRequest,
    RunnerResponse,
)


def test_request_requires_payload_for_upload_and_reconcile() -> None:
    account_id = str(uuid.uuid4())
    with pytest.raises(ValidationError):
        RunnerRequest(operation="upload_and_save_draft", account_id=account_id)

    with pytest.raises(ValidationError):
        RunnerRequest(operation="reconcile_draft", account_id=account_id)


def test_upload_requires_at_least_one_image_path() -> None:
    with pytest.raises(ValidationError):
        RunnerRequest(
            operation="upload_and_save_draft",
            account_id=str(uuid.uuid4()),
            payload={
                "idempotency_key": "acct_1:rend_1:v1",
                "title": "标题",
                "body": "正文",
                "image_paths": [],
            },
        )


def test_reconcile_allows_empty_image_paths() -> None:
    req = RunnerRequest(
        operation="reconcile_draft",
        account_id=str(uuid.uuid4()),
        payload={
            "idempotency_key": "acct_1:rend_1:v1",
            "title": "标题",
        },
    )
    assert req.payload is not None
    assert req.payload.idempotency_key == "acct_1:rend_1:v1"


def test_request_rejects_unknown_fields_and_invalid_urls() -> None:
    req, err = parse_request_json(
        '{"operation":"verify_session","account_id":"550e8400-e29b-41d4-a716-446655440000","unknown_field":1}'
    )
    assert req is None
    assert err is not None
    assert err.ok is False
    assert err.error is not None
    assert err.error.code == RunnerErrorCode.INVALID_INPUT

    with pytest.raises(ValidationError):
        RunnerRequest(
            operation="verify_session",
            account_id=str(uuid.uuid4()),
            base_url="ftp://creator.xiaohongshu.com",
        )


def test_response_makes_illegal_states_unrepresentable() -> None:
    # ok=True cannot carry an error
    with pytest.raises(ValidationError):
        RunnerResponse(
            ok=True,
            error=RunnerError(code=RunnerErrorCode.AUTH_EXPIRED, message="bad"),
        )

    # ok=False must carry an error
    with pytest.raises(ValidationError):
        RunnerResponse(ok=False)

    # reconcile_status=found requires remote_draft_id
    with pytest.raises(ValidationError):
        RunnerResponse(ok=True, reconcile_status=ReconcileStatus.FOUND)

    # reconcile_status=absent forbids remote_draft_id
    with pytest.raises(ValidationError):
        RunnerResponse(
            ok=True,
            reconcile_status=ReconcileStatus.ABSENT,
            remote_draft_id="xhs_draft_1",
        )

    # Valid canary response passes
    valid = RunnerResponse(
        ok=True,
        canary_checks=CanaryChecks(
            session_valid=True,
            dom_selectors_ok=True,
            api_reachable=True,
            details="ok",
        ),
    )
    assert valid.ok is True
