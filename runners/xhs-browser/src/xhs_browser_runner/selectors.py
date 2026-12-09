from __future__ import annotations

from dataclasses import dataclass
from typing import Any

from xhs_browser_runner.contracts import RunnerErrorCode


@dataclass(frozen=True)
class CreatorEndpoints:
    base_url: str

    @property
    def home_url(self) -> str:
        return f"{self.base_url}/new/home"

    @property
    def login_url(self) -> str:
        return f"{self.base_url}/login"

    @property
    def publish_image_url(self) -> str:
        return f"{self.base_url}/publish/publish?target=image"

    @property
    def draft_box_url(self) -> str:
        return f"{self.base_url}/new/note-manager?tab=draft"

    @property
    def user_info_api(self) -> str:
        return f"{self.base_url}/api/galaxy/user/info"

    @property
    def media_upload_api(self) -> str:
        return f"{self.base_url}/api/galaxy/creator/media/upload"

    @property
    def save_draft_api(self) -> str:
        return f"{self.base_url}/api/galaxy/creator/note/draft"

    @property
    def list_drafts_api(self) -> str:
        return f"{self.base_url}/api/galaxy/creator/note/drafts"


REQUIRED_PUBLISH_SELECTORS: dict[str, str] = {
    "upload_input": (
        "input[data-testid='xhs-image-upload'], "
        "input.upload-input[type='file'], "
        "input[type='file'][accept*='image']"
    ),
    "title_input": (
        "input[data-testid='xhs-title-input'], "
        "input.d-text[placeholder*='标题'], "
        "input[placeholder*='填写标题']"
    ),
    "body_editor": (
        "[data-testid='xhs-body-editor'], "
        "#post-textarea, "
        ".ql-editor[contenteditable='true'], "
        "textarea[name='body']"
    ),
    "ai_disclosure": (
        "input[data-testid='xhs-ai-disclosure'], "
        "[data-testid='xhs-ai-disclosure'] input[type='checkbox'], "
        ".ai-disclosure-toggle input[type='checkbox']"
    ),
    "save_draft_button": (
        "button[data-testid='xhs-save-draft-btn'], "
        "button:has-text('暂存离开'), "
        "button:has-text('存草稿')"
    ),
}

OPTIONAL_PUBLISH_SELECTORS: dict[str, str] = {
    "hashtag_input": "input[data-testid='xhs-hashtag-input']",
    "idempotency_input": "input[data-testid='xhs-idempotency-key']",
    "uploaded_image_item": (
        "[data-testid='uploaded-image-item'], "
        ".img-preview-area .img-item, "
        ".upload-success"
    ),
    "draft_saved_id": "[data-testid='xhs-draft-saved-id']",
    "draft_item": "[data-testid='xhs-draft-item'], .note-manager-list .draft-item",
}

CHALLENGE_SELECTORS: dict[RunnerErrorCode, str] = {
    RunnerErrorCode.CAPTCHA_REQUIRED: (
        "[data-testid='xhs-captcha-challenge'], "
        ".captcha-container, "
        "#captcha, "
        ".red-captcha"
    ),
    RunnerErrorCode.ACCOUNT_RISK: (
        "[data-testid='xhs-account-risk'], "
        ".account-risk-banner"
    ),
    RunnerErrorCode.AUTH_EXPIRED: (
        "[data-testid='xhs-login-form'], "
        ".login-box, "
        ".qrcode-login"
    ),
}

_CAPTCHA_URL_MARKERS = ("captcha", "verify", "slider", "redcaptcha")
_CAPTCHA_TEXT_MARKERS = (
    "安全验证",
    "滑块验证",
    "人机验证",
    "请完成安全验证",
    "captcha_required",
    "captcha verification",
)

_RISK_URL_MARKERS = ("account-risk", "/risk", "/ban", "/restrict", "/appeal")
_RISK_TEXT_MARKERS = (
    "账号异常",
    "账号已被限制",
    "风控限制",
    "禁止发布",
    "account_risk",
)

_AUTH_URL_MARKERS = ("/login", "/website-login", "/signin")
_AUTH_TEXT_MARKERS = (
    "扫码登录",
    "短信登录",
    "登录已过期",
    "请重新登录",
    "auth_expired",
)


def classify_api_payload(
    status: int,
    payload: dict[str, Any] | None,
) -> RunnerErrorCode | None:
    error_code = str(payload.get("error_code", "")).lower() if payload else ""
    code = payload.get("code") if payload else None
    msg = str(payload.get("msg") or payload.get("message") or "").lower() if payload else ""

    if (
        error_code == "captcha_required"
        or code in (300011, 461)
        or status == 461
        or any(marker in msg for marker in _CAPTCHA_TEXT_MARKERS)
    ):
        return RunnerErrorCode.CAPTCHA_REQUIRED

    if (
        error_code == "account_risk"
        or code in (300012, 40310)
        or any(marker in msg for marker in _RISK_TEXT_MARKERS)
    ):
        return RunnerErrorCode.ACCOUNT_RISK

    if (
        status == 401
        or error_code == "auth_expired"
        or code in (-100, 401, 10001)
        or any(marker in msg for marker in _AUTH_TEXT_MARKERS)
    ):
        return RunnerErrorCode.AUTH_EXPIRED

    return None


def classify_page_signals(
    *,
    url: str,
    http_status: int | None,
    body_text: str,
    matched_challenge_code: RunnerErrorCode | None,
) -> RunnerErrorCode | None:
    if matched_challenge_code is not None:
        return matched_challenge_code

    lower_url = url.lower()
    lower_body = body_text.lower()

    if (
        http_status == 461
        or any(marker in lower_url for marker in _CAPTCHA_URL_MARKERS)
        or any(marker in lower_body for marker in _CAPTCHA_TEXT_MARKERS)
    ):
        return RunnerErrorCode.CAPTCHA_REQUIRED

    if any(marker in lower_url for marker in _RISK_URL_MARKERS) or any(
        marker in lower_body for marker in _RISK_TEXT_MARKERS
    ):
        return RunnerErrorCode.ACCOUNT_RISK

    if (
        http_status == 401
        or any(marker in lower_url for marker in _AUTH_URL_MARKERS)
        or any(marker in lower_body for marker in _AUTH_TEXT_MARKERS)
    ):
        return RunnerErrorCode.AUTH_EXPIRED

    return None
