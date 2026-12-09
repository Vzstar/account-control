from __future__ import annotations

import asyncio
import base64
import contextlib
import json
import mimetypes
import os
import tempfile
import time
from pathlib import Path
from typing import Any

from playwright.async_api import Error as PlaywrightError
from playwright.async_api import Page, Response
from playwright.async_api import TimeoutError as PlaywrightTimeoutError

from xhs_browser_runner.contracts import (
    CanaryChecks,
    DraftPayload,
    ReconcileStatus,
    RunnerErrorCode,
    RunnerRequest,
    RunnerResponse,
)
from xhs_browser_runner.engine import EngineUnavailableError, open_browser_session
from xhs_browser_runner.selectors import (
    CHALLENGE_SELECTORS,
    OPTIONAL_PUBLISH_SELECTORS,
    REQUIRED_PUBLISH_SELECTORS,
    CreatorEndpoints,
    classify_api_payload,
    classify_page_signals,
)

DEFAULT_OPERATION_TIMEOUT_MS = 15_000
DEFAULT_INTERACTIVE_TIMEOUT_MS = 180_000


def _resolve_timeout_ms(request: RunnerRequest, default_ms: int) -> int:
    if request.timeout_ms is not None:
        return request.timeout_ms
    env_key = (
        "XHS_RUNNER_INTERACTIVE_TIMEOUT_MS"
        if request.operation == "open_interactive_session"
        else "XHS_RUNNER_TIMEOUT_MS"
    )
    raw = os.environ.get(env_key)
    if raw:
        with contextlib.suppress(ValueError):
            parsed = int(raw)
            if parsed >= 500:
                return parsed
    return default_ms


async def _capture_error_screenshot(page: Page, request: RunnerRequest, tag: str) -> str | None:
    try:
        diag_dir = Path(tempfile.gettempdir()) / "xhs_browser_runner_diagnostics"
        diag_dir.mkdir(parents=True, exist_ok=True)
        filename = f"{request.account_id}_{request.operation}_{tag}_{int(time.time() * 1000)}.png"
        path = diag_dir / filename
        await page.screenshot(path=str(path), full_page=False)
        return str(path)
    except Exception:
        return None


async def _safe_storage_state(page: Page) -> dict[str, Any] | None:
    try:
        return dict(await page.context.storage_state())
    except Exception:
        return None


async def _detect_page_challenge(
    page: Page,
    http_status: int | None,
) -> RunnerErrorCode | None:
    matched_code: RunnerErrorCode | None = None
    for code, selector in CHALLENGE_SELECTORS.items():
        try:
            if await page.locator(selector).count() > 0:
                matched_code = code
                break
        except Exception:
            continue

    body_text = ""
    with contextlib.suppress(Exception):
        body_text = await page.inner_text("body", timeout=2_000)

    return classify_page_signals(
        url=page.url,
        http_status=http_status,
        body_text=body_text,
        matched_challenge_code=matched_code,
    )


async def _browser_fetch_json(
    page: Page,
    *,
    url: str,
    method: str = "GET",
    headers: dict[str, str] | None = None,
    body: dict[str, Any] | None = None,
    timeout_ms: int = 10_000,
) -> dict[str, Any]:
    return await page.evaluate(
        """
        async ({ url, method, headers, body, timeoutMs }) => {
            const controller = new AbortController();
            const timer = setTimeout(() => controller.abort(), timeoutMs);
            try {
                const init = {
                    method,
                    credentials: "include",
                    headers: headers || {},
                    signal: controller.signal,
                };
                if (body !== null && body !== undefined) {
                    init.headers["Content-Type"] = "application/json";
                    init.body = JSON.stringify(body);
                }
                const resp = await fetch(url, init);
                const text = await resp.text();
                let data = null;
                try {
                    data = text ? JSON.parse(text) : null;
                } catch {
                    data = null;
                }
                return {
                    ok: resp.ok,
                    status: resp.status,
                    data,
                    text,
                    networkError: null,
                    aborted: false,
                };
            } catch (err) {
                return {
                    ok: false,
                    status: 0,
                    data: null,
                    text: "",
                    networkError: String(err && err.message ? err.message : err),
                    aborted: Boolean(err && err.name === "AbortError"),
                };
            } finally {
                clearTimeout(timer);
            }
        }
        """,
        {
            "url": url,
            "method": method,
            "headers": headers or {},
            "body": body,
            "timeoutMs": timeout_ms,
        },
    )


async def _check_required_publish_selectors(
    page: Page,
    *,
    require_ai_disclosure: bool = True,
) -> list[str]:
    missing: list[str] = []
    for name, selector in REQUIRED_PUBLISH_SELECTORS.items():
        if name == "ai_disclosure" and not require_ai_disclosure:
            continue
        try:
            count = await page.locator(selector).count()
        except Exception:
            count = 0
        if count == 0:
            missing.append(name)
    return missing


async def _navigate_with_status(
    page: Page,
    url: str,
    timeout_ms: int,
) -> tuple[int | None, RunnerErrorCode | None, str | None]:
    try:
        response = await page.goto(url, wait_until="domcontentloaded", timeout=timeout_ms)
        status = response.status if response is not None else None
        return status, None, None
    except PlaywrightTimeoutError as exc:
        return None, RunnerErrorCode.TRANSIENT_NETWORK, f"Navigation timed out for {url}: {exc}"
    except PlaywrightError as exc:
        return None, RunnerErrorCode.TRANSIENT_NETWORK, f"Navigation failed for {url}: {exc}"


async def _handle_verify_session(
    page: Page,
    request: RunnerRequest,
    endpoints: CreatorEndpoints,
    timeout_ms: int,
) -> RunnerResponse:
    status, nav_err, nav_msg = await _navigate_with_status(
        page, endpoints.publish_image_url, timeout_ms
    )
    if nav_err is not None:
        return RunnerResponse.failure(
            nav_err,
            nav_msg or "Failed to load creator publish page",
            canary_checks=CanaryChecks(
                session_valid=False,
                dom_selectors_ok=False,
                api_reachable=False,
                details=nav_msg or "navigation error",
            ),
        )

    challenge = await _detect_page_challenge(page, status)
    if challenge is not None:
        shot = await _capture_error_screenshot(page, request, challenge.value)
        return RunnerResponse.failure(
            challenge,
            f"Creator backend reported {challenge.value} at {page.url}",
            screenshot_path=shot,
            canary_checks=CanaryChecks(
                session_valid=False,
                dom_selectors_ok=False,
                api_reachable=status is not None and status < 500,
                details=f"Page blocked with {challenge.value}",
            ),
        )

    api_result = await _browser_fetch_json(
        page,
        url=endpoints.user_info_api,
        timeout_ms=min(timeout_ms, 10_000),
    )
    if api_result["networkError"]:
        return RunnerResponse.failure(
            RunnerErrorCode.TRANSIENT_NETWORK,
            f"User info API unreachable: {api_result['networkError']}",
            canary_checks=CanaryChecks(
                session_valid=False,
                dom_selectors_ok=False,
                api_reachable=False,
                details=f"API network error: {api_result['networkError']}",
            ),
        )

    api_status = int(api_result["status"])
    api_data = api_result["data"] if isinstance(api_result["data"], dict) else None
    api_challenge = classify_api_payload(api_status, api_data)
    if api_challenge is not None:
        shot = await _capture_error_screenshot(page, request, api_challenge.value)
        return RunnerResponse.failure(
            api_challenge,
            f"Session verification rejected with {api_challenge.value} (HTTP {api_status})",
            screenshot_path=shot,
            canary_checks=CanaryChecks(
                session_valid=False,
                dom_selectors_ok=False,
                api_reachable=True,
                details=f"API returned {api_challenge.value} (HTTP {api_status})",
            ),
        )

    api_ok = (
        api_status == 200
        and api_data is not None
        and (api_data.get("code") == 0 or api_data.get("success") is True)
    )
    if not api_ok:
        return RunnerResponse.failure(
            RunnerErrorCode.TRANSIENT_NETWORK,
            f"Unexpected user info API response (HTTP {api_status})",
            canary_checks=CanaryChecks(
                session_valid=False,
                dom_selectors_ok=False,
                api_reachable=False,
                details=f"Unexpected HTTP {api_status} from user info API",
            ),
        )

    missing_selectors = await _check_required_publish_selectors(page, require_ai_disclosure=True)
    if missing_selectors:
        shot = await _capture_error_screenshot(page, request, "selector_broken")
        detail = f"Missing required creator DOM selectors: {', '.join(missing_selectors)}"
        return RunnerResponse.failure(
            RunnerErrorCode.SELECTOR_BROKEN,
            detail,
            screenshot_path=shot,
            canary_checks=CanaryChecks(
                session_valid=True,
                dom_selectors_ok=False,
                api_reachable=True,
                details=detail,
            ),
            updated_storage_state=await _safe_storage_state(page),
        )

    return RunnerResponse(
        ok=True,
        updated_storage_state=await _safe_storage_state(page),
        canary_checks=CanaryChecks(
            session_valid=True,
            dom_selectors_ok=True,
            api_reachable=True,
            details="Session, creator API, and publish DOM selectors verified",
        ),
    )


def _format_body_with_hashtags(payload: DraftPayload, has_hashtag_input: bool) -> str:
    if has_hashtag_input or not payload.hashtags:
        return payload.body
    tags = " ".join(
        tag if tag.startswith("#") else f"#{tag}" for tag in payload.hashtags if tag.strip()
    )
    if not tags:
        return payload.body
    return f"{payload.body}\n\n{tags}".strip()


def _extract_draft_id_from_payload(data: Any) -> str | None:
    if not isinstance(data, dict):
        return None
    nested = data.get("data")
    if isinstance(nested, dict):
        for key in ("draft_id", "remote_draft_id", "note_id", "id"):
            val = nested.get(key)
            if isinstance(val, str) and val.strip():
                return val.strip()
    for key in ("draft_id", "remote_draft_id", "note_id", "id"):
        val = data.get(key)
        if isinstance(val, str) and val.strip():
            return val.strip()
    return None


async def _upload_and_save_via_dom(
    page: Page,
    request: RunnerRequest,
    payload: DraftPayload,
    endpoints: CreatorEndpoints,
    timeout_ms: int,
) -> RunnerResponse:
    missing = await _check_required_publish_selectors(
        page, require_ai_disclosure=payload.ai_disclosure_enabled
    )
    if missing:
        shot = await _capture_error_screenshot(page, request, "selector_broken")
        return RunnerResponse.failure(
            RunnerErrorCode.SELECTOR_BROKEN,
            f"Missing required publish DOM selectors: {', '.join(missing)}",
            screenshot_path=shot,
        )

    try:
        upload_input = page.locator(REQUIRED_PUBLISH_SELECTORS["upload_input"]).first
        await upload_input.set_input_files(payload.image_paths, timeout=timeout_ms)

        uploaded_items = page.locator(OPTIONAL_PUBLISH_SELECTORS["uploaded_image_item"])
        deadline = time.monotonic() + (timeout_ms / 1000.0)
        while time.monotonic() < deadline:
            if await uploaded_items.count() >= len(payload.image_paths):
                break
            await asyncio.sleep(0.05)

        title_input = page.locator(REQUIRED_PUBLISH_SELECTORS["title_input"]).first
        await title_input.fill(payload.title, timeout=timeout_ms)

        hashtag_locator = page.locator(OPTIONAL_PUBLISH_SELECTORS["hashtag_input"])
        has_hashtag_input = await hashtag_locator.count() > 0
        if has_hashtag_input and payload.hashtags:
            await hashtag_locator.first.fill(" ".join(payload.hashtags), timeout=timeout_ms)

        body_text = _format_body_with_hashtags(payload, has_hashtag_input=has_hashtag_input)
        body_locator = page.locator(REQUIRED_PUBLISH_SELECTORS["body_editor"]).first
        tag_name = await body_locator.evaluate("el => el.tagName.toLowerCase()")
        if tag_name in ("textarea", "input"):
            await body_locator.fill(body_text, timeout=timeout_ms)
        else:
            await body_locator.click(timeout=timeout_ms)
            await body_locator.fill(body_text, timeout=timeout_ms)

        ai_toggle = page.locator(REQUIRED_PUBLISH_SELECTORS["ai_disclosure"]).first
        if await ai_toggle.count() > 0:
            is_checked = await ai_toggle.is_checked()
            if payload.ai_disclosure_enabled != is_checked:
                await ai_toggle.set_checked(payload.ai_disclosure_enabled, timeout=timeout_ms)

        idem_locator = page.locator(OPTIONAL_PUBLISH_SELECTORS["idempotency_input"])
        if await idem_locator.count() > 0:
            idem_el = idem_locator.first
            input_type = await idem_el.get_attribute("type")
            if input_type == "hidden":
                await idem_el.evaluate(
                    "(el, val) => { el.value = val; el.dispatchEvent(new Event('input', { bubbles: true })); }",
                    payload.idempotency_key,
                )
            else:
                await idem_el.fill(payload.idempotency_key, timeout=timeout_ms)
    except PlaywrightTimeoutError as exc:
        shot = await _capture_error_screenshot(page, request, "selector_broken")
        return RunnerResponse.failure(
            RunnerErrorCode.SELECTOR_BROKEN,
            f"Timed out interacting with publish form before submit: {exc}",
            screenshot_path=shot,
        )
    except PlaywrightError as exc:
        shot = await _capture_error_screenshot(page, request, "transient_network")
        return RunnerResponse.failure(
            RunnerErrorCode.TRANSIENT_NETWORK,
            f"Pre-submit form interaction failed: {exc}",
            screenshot_path=shot,
        )

    async def inject_idempotency_header(route: Any) -> None:
        headers = dict(route.request.headers)
        headers.setdefault("x-idempotency-key", payload.idempotency_key)
        await route.continue_(headers=headers)

    await page.route("**/api/galaxy/creator/note/draft*", inject_idempotency_header)

    save_response_future: asyncio.Future[tuple[int, dict[str, Any] | None]] = (
        asyncio.get_running_loop().create_future()
    )
    request_failed_future: asyncio.Future[str] = asyncio.get_running_loop().create_future()

    def on_response(resp: Response) -> None:
        if "/api/galaxy/creator/note/draft" in resp.url and resp.request.method == "POST":
            async def _read_resp() -> None:
                parsed: dict[str, Any] | None = None
                with contextlib.suppress(Exception):
                    parsed = await resp.json()
                if not save_response_future.done():
                    save_response_future.set_result((resp.status, parsed))

            asyncio.create_task(_read_resp())

    def on_request_failed(req: Any) -> None:
        if "/api/galaxy/creator/note/draft" in req.url and req.method == "POST":
            if not request_failed_future.done():
                request_failed_future.set_result(str(req.failure or "request failed"))

    page.on("response", on_response)
    page.on("requestfailed", on_request_failed)

    try:
        save_btn = page.locator(REQUIRED_PUBLISH_SELECTORS["save_draft_button"]).first
        # Submit boundary: any network/timeout failure after clicking save MUST return submit_ambiguous.
        await save_btn.click(timeout=timeout_ms)

        done, _ = await asyncio.wait(
            {save_response_future, request_failed_future},
            timeout=timeout_ms / 1000.0,
            return_when=asyncio.FIRST_COMPLETED,
        )

        if not done:
            shot = await _capture_error_screenshot(page, request, "submit_ambiguous")
            return RunnerResponse.failure(
                RunnerErrorCode.SUBMIT_AMBIGUOUS,
                "Timed out waiting for draft save confirmation after submit started",
                screenshot_path=shot,
            )

        if request_failed_future in done:
            failure_reason = request_failed_future.result()
            shot = await _capture_error_screenshot(page, request, "submit_ambiguous")
            return RunnerResponse.failure(
                RunnerErrorCode.SUBMIT_AMBIGUOUS,
                f"Draft submit connection interrupted: {failure_reason}",
                screenshot_path=shot,
            )

        resp_status, resp_data = save_response_future.result()
        challenge = classify_api_payload(resp_status, resp_data)
        if challenge is not None:
            shot = await _capture_error_screenshot(page, request, challenge.value)
            return RunnerResponse.failure(
                challenge,
                f"Draft save blocked by {challenge.value} (HTTP {resp_status})",
                screenshot_path=shot,
            )

        if resp_status >= 500 or resp_status == 0:
            shot = await _capture_error_screenshot(page, request, "submit_ambiguous")
            return RunnerResponse.failure(
                RunnerErrorCode.SUBMIT_AMBIGUOUS,
                f"Draft save returned ambiguous server status HTTP {resp_status}",
                screenshot_path=shot,
            )

        remote_draft_id = _extract_draft_id_from_payload(resp_data)
        if not remote_draft_id:
            dom_id_locator = page.locator(OPTIONAL_PUBLISH_SELECTORS["draft_saved_id"])
            if await dom_id_locator.count() > 0:
                text = (await dom_id_locator.first.inner_text()).strip()
                if text:
                    remote_draft_id = text

        if not remote_draft_id:
            shot = await _capture_error_screenshot(page, request, "submit_ambiguous")
            return RunnerResponse.failure(
                RunnerErrorCode.SUBMIT_AMBIGUOUS,
                "Draft save completed without a parseable remote_draft_id",
                screenshot_path=shot,
            )

        return RunnerResponse(
            ok=True,
            remote_draft_id=remote_draft_id,
            updated_storage_state=await _safe_storage_state(page),
        )
    except (PlaywrightTimeoutError, PlaywrightError) as exc:
        shot = await _capture_error_screenshot(page, request, "submit_ambiguous")
        return RunnerResponse.failure(
            RunnerErrorCode.SUBMIT_AMBIGUOUS,
            f"Interrupted during draft submission: {exc}",
            screenshot_path=shot,
        )
    finally:
        with contextlib.suppress(Exception):
            page.remove_listener("response", on_response)
            page.remove_listener("requestfailed", on_request_failed)
            await page.unroute("**/api/galaxy/creator/note/draft*", inject_idempotency_header)


async def _upload_and_save_via_hybrid_fetch(
    page: Page,
    request: RunnerRequest,
    payload: DraftPayload,
    endpoints: CreatorEndpoints,
    timeout_ms: int,
) -> RunnerResponse:
    uploaded_file_ids: list[str] = []
    for image_path_str in payload.image_paths:
        image_path = Path(image_path_str)
        raw_bytes = image_path.read_bytes()
        mime_type = mimetypes.guess_type(image_path.name)[0] or "image/png"
        encoded = base64.b64encode(raw_bytes).decode("ascii")

        upload_res = await _browser_fetch_json(
            page,
            url=endpoints.media_upload_api,
            method="POST",
            headers={"X-Idempotency-Key": payload.idempotency_key},
            body={
                "filename": image_path.name,
                "mime_type": mime_type,
                "content_base64": encoded,
            },
            timeout_ms=timeout_ms,
        )
        if upload_res["networkError"]:
            return RunnerResponse.failure(
                RunnerErrorCode.TRANSIENT_NETWORK,
                f"Media upload failed before submit: {upload_res['networkError']}",
            )
        upload_status = int(upload_res["status"])
        upload_data = upload_res["data"] if isinstance(upload_res["data"], dict) else None
        challenge = classify_api_payload(upload_status, upload_data)
        if challenge is not None:
            return RunnerResponse.failure(
                challenge,
                f"Media upload rejected with {challenge.value} (HTTP {upload_status})",
            )
        if upload_status != 200 or upload_data is None:
            return RunnerResponse.failure(
                RunnerErrorCode.TRANSIENT_NETWORK,
                f"Media upload failed with HTTP {upload_status}",
            )
        nested = upload_data.get("data") if isinstance(upload_data.get("data"), dict) else {}
        file_id = nested.get("file_id") or upload_data.get("file_id")
        if not isinstance(file_id, str) or not file_id:
            return RunnerResponse.failure(
                RunnerErrorCode.TRANSIENT_NETWORK,
                "Media upload response missing file_id",
            )
        uploaded_file_ids.append(file_id)

    # Submit boundary: failure once save_draft_api POST is dispatched MUST return submit_ambiguous.
    save_res = await _browser_fetch_json(
        page,
        url=endpoints.save_draft_api,
        method="POST",
        headers={"X-Idempotency-Key": payload.idempotency_key},
        body={
            "idempotency_key": payload.idempotency_key,
            "title": payload.title,
            "body": payload.body,
            "hashtags": payload.hashtags,
            "image_file_ids": uploaded_file_ids,
            "ai_disclosure_enabled": payload.ai_disclosure_enabled,
            "save_as_draft": True,
        },
        timeout_ms=timeout_ms,
    )

    if save_res["networkError"] or save_res["aborted"]:
        return RunnerResponse.failure(
            RunnerErrorCode.SUBMIT_AMBIGUOUS,
            f"Hybrid fetch draft submit interrupted: {save_res['networkError'] or 'timeout'}",
        )

    save_status = int(save_res["status"])
    save_data = save_res["data"] if isinstance(save_res["data"], dict) else None
    challenge = classify_api_payload(save_status, save_data)
    if challenge is not None:
        return RunnerResponse.failure(
            challenge,
            f"Hybrid fetch draft submit rejected with {challenge.value} (HTTP {save_status})",
        )

    if save_status >= 500 or save_status == 0:
        return RunnerResponse.failure(
            RunnerErrorCode.SUBMIT_AMBIGUOUS,
            f"Hybrid fetch draft submit returned HTTP {save_status}",
        )

    remote_draft_id = _extract_draft_id_from_payload(save_data)
    if not remote_draft_id:
        return RunnerResponse.failure(
            RunnerErrorCode.SUBMIT_AMBIGUOUS,
            "Hybrid fetch draft submit response missing remote_draft_id",
        )

    return RunnerResponse(
        ok=True,
        remote_draft_id=remote_draft_id,
        updated_storage_state=await _safe_storage_state(page),
    )


async def _handle_upload_and_save_draft(
    page: Page,
    request: RunnerRequest,
    endpoints: CreatorEndpoints,
    timeout_ms: int,
) -> RunnerResponse:
    assert request.payload is not None
    payload = request.payload

    status, nav_err, nav_msg = await _navigate_with_status(
        page, endpoints.publish_image_url, timeout_ms
    )
    if nav_err is not None:
        return RunnerResponse.failure(nav_err, nav_msg or "Failed to load publish page")

    challenge = await _detect_page_challenge(page, status)
    if challenge is not None:
        shot = await _capture_error_screenshot(page, request, challenge.value)
        return RunnerResponse.failure(
            challenge,
            f"Publish page blocked by {challenge.value} at {page.url}",
            screenshot_path=shot,
        )

    if request.transport == "hybrid_fetch":
        return await _upload_and_save_via_hybrid_fetch(
            page, request, payload, endpoints, timeout_ms
        )
    return await _upload_and_save_via_dom(page, request, payload, endpoints, timeout_ms)


def _match_draft_entry(
    drafts: list[dict[str, Any]],
    *,
    idempotency_key: str,
    title: str,
) -> str | None:
    for item in drafts:
        draft_id = str(item.get("draft_id") or item.get("id") or "").strip()
        if not draft_id:
            continue
        if str(item.get("idempotency_key") or "").strip() == idempotency_key:
            return draft_id
    for item in drafts:
        draft_id = str(item.get("draft_id") or item.get("id") or "").strip()
        if not draft_id:
            continue
        if str(item.get("title") or "").strip() == title:
            return draft_id
    return None


async def _handle_reconcile_draft(
    page: Page,
    request: RunnerRequest,
    endpoints: CreatorEndpoints,
    timeout_ms: int,
) -> RunnerResponse:
    assert request.payload is not None
    payload = request.payload

    status, nav_err, nav_msg = await _navigate_with_status(
        page, endpoints.draft_box_url, timeout_ms
    )
    if nav_err is not None:
        return RunnerResponse(
            ok=True,
            reconcile_status=ReconcileStatus.INDETERMINATE,
            updated_storage_state=await _safe_storage_state(page),
        )

    challenge = await _detect_page_challenge(page, status)
    if challenge is not None:
        shot = await _capture_error_screenshot(page, request, challenge.value)
        return RunnerResponse.failure(
            challenge,
            f"Draft reconciliation blocked by {challenge.value} at {page.url}",
            screenshot_path=shot,
        )

    api_res = await _browser_fetch_json(
        page,
        url=endpoints.list_drafts_api,
        timeout_ms=timeout_ms,
    )
    storage_state = await _safe_storage_state(page)

    if api_res["networkError"] or api_res["aborted"]:
        return RunnerResponse(
            ok=True,
            reconcile_status=ReconcileStatus.INDETERMINATE,
            updated_storage_state=storage_state,
        )

    api_status = int(api_res["status"])
    api_data = api_res["data"] if isinstance(api_res["data"], dict) else None
    api_challenge = classify_api_payload(api_status, api_data)
    if api_challenge is not None:
        shot = await _capture_error_screenshot(page, request, api_challenge.value)
        return RunnerResponse.failure(
            api_challenge,
            f"Draft list API returned {api_challenge.value} (HTTP {api_status})",
            screenshot_path=shot,
        )

    if api_status == 200 and api_data is not None:
        nested = api_data.get("data")
        raw_drafts = (
            nested.get("drafts")
            if isinstance(nested, dict) and isinstance(nested.get("drafts"), list)
            else api_data.get("drafts")
        )
        if not isinstance(raw_drafts, list):
            return RunnerResponse(
                ok=True,
                reconcile_status=ReconcileStatus.INDETERMINATE,
                updated_storage_state=storage_state,
            )

        matched_id = _match_draft_entry(
            [d for d in raw_drafts if isinstance(d, dict)],
            idempotency_key=payload.idempotency_key,
            title=payload.title,
        )
        if matched_id is not None:
            return RunnerResponse(
                ok=True,
                remote_draft_id=matched_id,
                reconcile_status=ReconcileStatus.FOUND,
                updated_storage_state=storage_state,
            )
        return RunnerResponse(
            ok=True,
            reconcile_status=ReconcileStatus.ABSENT,
            updated_storage_state=storage_state,
        )

    if api_status == 404:
        dom_drafts: list[dict[str, Any]] = []
        items = page.locator(OPTIONAL_PUBLISH_SELECTORS["draft_item"])
        count = await items.count()
        for idx in range(count):
            el = items.nth(idx)
            dom_drafts.append(
                {
                    "draft_id": await el.get_attribute("data-draft-id") or "",
                    "idempotency_key": await el.get_attribute("data-idempotency-key") or "",
                    "title": (await el.inner_text()).strip(),
                }
            )
        matched_id = _match_draft_entry(
            dom_drafts,
            idempotency_key=payload.idempotency_key,
            title=payload.title,
        )
        if matched_id is not None:
            return RunnerResponse(
                ok=True,
                remote_draft_id=matched_id,
                reconcile_status=ReconcileStatus.FOUND,
                updated_storage_state=storage_state,
            )
        return RunnerResponse(
            ok=True,
            reconcile_status=ReconcileStatus.ABSENT,
            updated_storage_state=storage_state,
        )

    return RunnerResponse(
        ok=True,
        reconcile_status=ReconcileStatus.INDETERMINATE,
        updated_storage_state=storage_state,
    )


async def _handle_open_interactive_session(
    page: Page,
    request: RunnerRequest,
    endpoints: CreatorEndpoints,
    timeout_ms: int,
) -> RunnerResponse:
    target_url = endpoints.home_url if request.storage_state else endpoints.login_url
    _, nav_err, nav_msg = await _navigate_with_status(page, target_url, min(timeout_ms, 15_000))
    if nav_err is not None:
        return RunnerResponse.failure(
            nav_err,
            nav_msg or "Failed to open interactive login page",
        )

    deadline = time.monotonic() + (timeout_ms / 1000.0)
    last_verified_state: dict[str, Any] | None = None

    while time.monotonic() < deadline:
        if page.is_closed():
            if last_verified_state is not None:
                return RunnerResponse(ok=True, updated_storage_state=last_verified_state)
            return RunnerResponse.failure(
                RunnerErrorCode.AUTH_EXPIRED,
                "Interactive browser window was closed before login completed",
            )

        with contextlib.suppress(Exception):
            api_res = await _browser_fetch_json(
                page,
                url=endpoints.user_info_api,
                timeout_ms=3_000,
            )
            api_data = api_res["data"] if isinstance(api_res["data"], dict) else None
            if (
                int(api_res["status"]) == 200
                and api_data is not None
                and (api_data.get("code") == 0 or api_data.get("success") is True)
            ):
                challenge = await _detect_page_challenge(page, 200)
                if challenge is None:
                    state = await _safe_storage_state(page)
                    if state is not None:
                        last_verified_state = state
                        return RunnerResponse(ok=True, updated_storage_state=state)

        await asyncio.sleep(0.25)

    return RunnerResponse.failure(
        RunnerErrorCode.AUTH_EXPIRED,
        f"Interactive login session timed out after {timeout_ms}ms without authentication confirmation",
    )


async def execute_request(
    request: RunnerRequest,
    *,
    har_path: Path | None = None,
    trace_path: Path | None = None,
    timings: dict[str, float] | None = None,
) -> RunnerResponse:
    if request.operation == "upload_and_save_draft":
        assert request.payload is not None
        missing_files = [
            p for p in request.payload.image_paths if not Path(p).is_file()
        ]
        if missing_files:
            return RunnerResponse.failure(
                RunnerErrorCode.INVALID_INPUT,
                f"Image file(s) not found: {', '.join(missing_files)}",
            )

    endpoints = CreatorEndpoints(request.base_url)
    default_timeout = (
        DEFAULT_INTERACTIVE_TIMEOUT_MS
        if request.operation == "open_interactive_session"
        else DEFAULT_OPERATION_TIMEOUT_MS
    )
    timeout_ms = _resolve_timeout_ms(request, default_timeout)
    headless = (
        request.headless
        if request.headless is not None
        else (request.operation != "open_interactive_session")
    )

    try:
        async with open_browser_session(
            engine=request.engine,
            headless=headless,
            proxy=request.proxy,
            storage_state=request.storage_state,
            har_path=har_path,
            trace_path=trace_path,
            timings=timings,
        ) as session:
            if request.operation == "verify_session":
                return await _handle_verify_session(session.page, request, endpoints, timeout_ms)
            if request.operation == "upload_and_save_draft":
                return await _handle_upload_and_save_draft(
                    session.page, request, endpoints, timeout_ms
                )
            if request.operation == "reconcile_draft":
                return await _handle_reconcile_draft(session.page, request, endpoints, timeout_ms)
            if request.operation == "open_interactive_session":
                return await _handle_open_interactive_session(
                    session.page, request, endpoints, timeout_ms
                )
            return RunnerResponse.failure(
                RunnerErrorCode.INVALID_INPUT,
                f"Unsupported operation: {request.operation}",
            )
    except EngineUnavailableError as exc:
        return RunnerResponse.failure(
            RunnerErrorCode.INVALID_INPUT,
            str(exc),
        )
    except Exception as exc:
        return RunnerResponse.failure(
            RunnerErrorCode.TRANSIENT_NETWORK,
            f"Unexpected browser runner error: {exc}",
        )
