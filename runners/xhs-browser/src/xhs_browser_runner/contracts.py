from __future__ import annotations

from enum import StrEnum
from typing import Any, Literal
from urllib.parse import urlparse
from uuid import UUID

from pydantic import BaseModel, ConfigDict, Field, field_validator, model_validator

OperationType = Literal[
    "verify_session",
    "upload_and_save_draft",
    "reconcile_draft",
    "open_interactive_session",
]
PlatformType = Literal["xiaohongshu"]
EngineType = Literal["camoufox", "playwright"]
TransportType = Literal["dom", "hybrid_fetch"]
ProxyScheme = Literal["http", "socks5"]


class RunnerErrorCode(StrEnum):
    AUTH_EXPIRED = "auth_expired"
    CAPTCHA_REQUIRED = "captcha_required"
    ACCOUNT_RISK = "account_risk"
    TRANSIENT_NETWORK = "transient_network"
    SUBMIT_AMBIGUOUS = "submit_ambiguous"
    SELECTOR_BROKEN = "selector_broken"
    INVALID_INPUT = "invalid_input"


class ReconcileStatus(StrEnum):
    FOUND = "found"
    ABSENT = "absent"
    INDETERMINATE = "indeterminate"


class ProxyConfig(BaseModel):
    model_config = ConfigDict(extra="forbid")

    scheme: ProxyScheme
    host: str
    port: int = Field(ge=1, le=65535)
    username: str | None = None
    password: str | None = None

    @field_validator("host")
    @classmethod
    def validate_host(cls, value: str) -> str:
        cleaned = value.strip()
        if not cleaned:
            raise ValueError("proxy.host must be non-empty")
        return cleaned

    def to_playwright_proxy(self) -> dict[str, str]:
        proxy: dict[str, str] = {"server": f"{self.scheme}://{self.host}:{self.port}"}
        if self.username is not None:
            proxy["username"] = self.username
        if self.password is not None:
            proxy["password"] = self.password
        return proxy


class DraftPayload(BaseModel):
    model_config = ConfigDict(extra="forbid")

    idempotency_key: str
    title: str
    body: str = ""
    hashtags: list[str] = Field(default_factory=list)
    image_paths: list[str] = Field(default_factory=list)
    ai_disclosure_enabled: bool = True

    @field_validator("idempotency_key", "title")
    @classmethod
    def validate_non_empty(cls, value: str) -> str:
        cleaned = value.strip()
        if not cleaned:
            raise ValueError("field must be non-empty")
        return cleaned


class RunnerRequest(BaseModel):
    model_config = ConfigDict(extra="forbid")

    operation: OperationType
    account_id: UUID
    platform: PlatformType = "xiaohongshu"
    engine: EngineType = "playwright"
    transport: TransportType = "dom"
    base_url: str = "https://creator.xiaohongshu.com"
    proxy: ProxyConfig | None = None
    storage_state: dict[str, Any] | None = None
    payload: DraftPayload | None = None
    timeout_ms: int | None = Field(default=None, ge=500, le=600_000)
    headless: bool | None = None

    @field_validator("base_url")
    @classmethod
    def validate_base_url(cls, value: str) -> str:
        parsed = urlparse(value.strip())
        if parsed.scheme not in ("http", "https") or not parsed.netloc:
            raise ValueError("base_url must be a valid http or https URL")
        return value.strip().rstrip("/")

    @model_validator(mode="after")
    def validate_operation_invariants(self) -> RunnerRequest:
        if self.operation == "upload_and_save_draft":
            if self.payload is None:
                raise ValueError("payload is required for upload_and_save_draft")
            if not self.payload.image_paths:
                raise ValueError("payload.image_paths must contain at least one image")
        elif self.operation == "reconcile_draft":
            if self.payload is None:
                raise ValueError("payload is required for reconcile_draft")
        return self


class CanaryChecks(BaseModel):
    model_config = ConfigDict(extra="forbid")

    session_valid: bool
    dom_selectors_ok: bool
    api_reachable: bool
    details: str


class RunnerError(BaseModel):
    model_config = ConfigDict(extra="forbid")

    code: RunnerErrorCode
    message: str
    screenshot_path: str | None = None


class RunnerResponse(BaseModel):
    model_config = ConfigDict(extra="forbid")

    ok: bool
    updated_storage_state: dict[str, Any] | None = None
    remote_draft_id: str | None = None
    reconcile_status: ReconcileStatus | None = None
    canary_checks: CanaryChecks | None = None
    error: RunnerError | None = None

    @model_validator(mode="after")
    def validate_response_invariants(self) -> RunnerResponse:
        if self.ok and self.error is not None:
            raise ValueError("error must be null when ok is true")
        if not self.ok and self.error is None:
            raise ValueError("error is required when ok is false")
        if self.reconcile_status == ReconcileStatus.FOUND and not self.remote_draft_id:
            raise ValueError("remote_draft_id is required when reconcile_status is found")
        if self.reconcile_status in (
            ReconcileStatus.ABSENT,
            ReconcileStatus.INDETERMINATE,
        ) and self.remote_draft_id is not None:
            raise ValueError(
                "remote_draft_id must be null when reconcile_status is absent or indeterminate"
            )
        return self

    @classmethod
    def failure(
        cls,
        code: RunnerErrorCode,
        message: str,
        *,
        screenshot_path: str | None = None,
        canary_checks: CanaryChecks | None = None,
        updated_storage_state: dict[str, Any] | None = None,
    ) -> RunnerResponse:
        return cls(
            ok=False,
            updated_storage_state=updated_storage_state,
            canary_checks=canary_checks,
            error=RunnerError(
                code=code,
                message=message,
                screenshot_path=screenshot_path,
            ),
        )
