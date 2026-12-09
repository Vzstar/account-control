from __future__ import annotations

import contextlib
import importlib.metadata
import os
import time
from collections.abc import AsyncIterator
from dataclasses import dataclass
from pathlib import Path
from typing import Any

from playwright.async_api import Browser, BrowserContext, Page, async_playwright

from xhs_browser_runner.contracts import EngineType, ProxyConfig


class EngineUnavailableError(RuntimeError):
    """Raised when the requested browser engine or its binary is unavailable."""


@dataclass(frozen=True)
class EngineCapabilities:
    engine: EngineType
    package_installed: bool
    package_version: str | None
    binary_installed: bool
    binary_path: str | None
    detail: str


@dataclass
class BrowserSession:
    engine: EngineType
    browser: Browser
    context: BrowserContext
    page: Page
    har_path: Path | None = None
    trace_path: Path | None = None


def _resolve_playwright_launch_target() -> tuple[dict[str, Any], str | None, str]:
    override = os.environ.get("XHS_RUNNER_CHROMIUM_PATH")
    if override and os.path.exists(override):
        return {"executable_path": override}, override, "ready (XHS_RUNNER_CHROMIUM_PATH)"

    default_path = _find_playwright_chromium_binary()
    if default_path and os.path.exists(default_path):
        return {}, default_path, "ready (playwright managed chromium)"

    local_app_data = os.environ.get("LOCALAPPDATA")
    if local_app_data:
        ms_pw_root = Path(local_app_data) / "ms-playwright"
        if ms_pw_root.is_dir():
            candidates = sorted(
                list(ms_pw_root.glob("chromium-*/chrome-win64/chrome.exe"))
                + list(ms_pw_root.glob("chromium-*/chrome-win/chrome.exe")),
                reverse=True,
            )
            for candidate in candidates:
                if candidate.is_file():
                    path_str = str(candidate)
                    return (
                        {"executable_path": path_str},
                        path_str,
                        f"ready (cached {candidate.parents[1].name})",
                    )

    for channel, win_paths in (
        (
            "chrome",
            (
                r"C:\Program Files\Google\Chrome\Application\chrome.exe",
                r"C:\Program Files (x86)\Google\Chrome\Application\chrome.exe",
            ),
        ),
        (
            "msedge",
            (
                r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
                r"C:\Program Files\Microsoft\Edge\Application\msedge.exe",
            ),
        ),
    ):
        for path_str in win_paths:
            if os.path.exists(path_str):
                return {"channel": channel}, path_str, f"ready (system channel={channel})"

    for linux_path in (
        "/usr/bin/chromium",
        "/usr/bin/chromium-browser",
        "/usr/bin/google-chrome",
    ):
        if os.path.exists(linux_path):
            return {"executable_path": linux_path}, linux_path, f"ready (system {linux_path})"

    return {}, default_path, "playwright installed but chromium binary missing (run `playwright install chromium`)"


def probe_engine_availability(engine: EngineType) -> EngineCapabilities:
    if engine == "playwright":
        try:
            version = importlib.metadata.version("playwright")
        except importlib.metadata.PackageNotFoundError:
            return EngineCapabilities(
                engine="playwright",
                package_installed=False,
                package_version=None,
                binary_installed=False,
                binary_path=None,
                detail="playwright package not installed",
            )

        _, binary_path, detail = _resolve_playwright_launch_target()
        installed = bool(binary_path and os.path.exists(binary_path))
        return EngineCapabilities(
            engine="playwright",
            package_installed=True,
            package_version=version,
            binary_installed=installed,
            binary_path=binary_path if installed else None,
            detail=detail,
        )

    try:
        version = importlib.metadata.version("camoufox")
    except importlib.metadata.PackageNotFoundError:
        return EngineCapabilities(
            engine="camoufox",
            package_installed=False,
            package_version=None,
            binary_installed=False,
            binary_path=None,
            detail="camoufox package not installed (install extra `camoufox`)",
        )

    try:
        from camoufox.pkgman import camoufox_path

        bin_path = str(camoufox_path(download_if_missing=False))
        exists = os.path.exists(bin_path)
        return EngineCapabilities(
            engine="camoufox",
            package_installed=True,
            package_version=version,
            binary_installed=exists,
            binary_path=bin_path if exists else None,
            detail="ready" if exists else "camoufox package installed but browser binary missing",
        )
    except Exception as exc:
        return EngineCapabilities(
            engine="camoufox",
            package_installed=True,
            package_version=version,
            binary_installed=False,
            binary_path=None,
            detail=f"camoufox binary unavailable: {exc}",
        )


def _find_playwright_chromium_binary() -> str | None:
    try:
        from playwright.sync_api import sync_playwright

        with sync_playwright() as pw:
            return pw.chromium.executable_path
    except Exception:
        return None


@contextlib.asynccontextmanager
async def open_browser_session(
    *,
    engine: EngineType,
    headless: bool,
    proxy: ProxyConfig | None,
    storage_state: dict[str, Any] | None,
    har_path: Path | None = None,
    trace_path: Path | None = None,
    timings: dict[str, float] | None = None,
) -> AsyncIterator[BrowserSession]:
    t_launch_start = time.perf_counter()
    proxy_dict = proxy.to_playwright_proxy() if proxy is not None else None
    context_kwargs: dict[str, Any] = {
        "viewport": {"width": 1280, "height": 840},
        "locale": "zh-CN",
    }
    if storage_state is not None:
        context_kwargs["storage_state"] = storage_state
    if har_path is not None:
        har_path.parent.mkdir(parents=True, exist_ok=True)
        context_kwargs["record_har_path"] = str(har_path)

    if engine == "playwright":
        target_kwargs, _, _ = _resolve_playwright_launch_target()
        launch_args = ["--disable-blink-features=AutomationControlled"]
        if os.environ.get("XHS_RUNNER_NO_SANDBOX") == "1":
            launch_args.extend(["--no-sandbox", "--disable-dev-shm-usage"])
        async with async_playwright() as pw:
            launch_kwargs: dict[str, Any] = {
                "headless": headless,
                "args": launch_args,
                **target_kwargs,
            }
            if proxy_dict is not None:
                launch_kwargs["proxy"] = proxy_dict

            try:
                browser = await pw.chromium.launch(**launch_kwargs)
            except Exception as exc:
                raise EngineUnavailableError(
                    f"Failed to launch playwright chromium: {exc}"
                ) from exc

            try:
                context = await browser.new_context(**context_kwargs)
                if trace_path is not None:
                    trace_path.parent.mkdir(parents=True, exist_ok=True)
                    await context.tracing.start(screenshots=True, snapshots=True)
                page = await context.new_page()
                if timings is not None:
                    timings["launch_ms"] = (time.perf_counter() - t_launch_start) * 1000.0
                try:
                    yield BrowserSession(
                        engine=engine,
                        browser=browser,
                        context=context,
                        page=page,
                        har_path=har_path,
                        trace_path=trace_path,
                    )
                finally:
                    if trace_path is not None:
                        with contextlib.suppress(Exception):
                            await context.tracing.stop(path=str(trace_path))
                    with contextlib.suppress(Exception):
                        await context.close()
            finally:
                with contextlib.suppress(Exception):
                    await browser.close()
        return

    if engine == "camoufox":
        caps = probe_engine_availability("camoufox")
        if not caps.package_installed or not caps.binary_installed:
            raise EngineUnavailableError(caps.detail)

        try:
            from camoufox.async_api import AsyncCamoufox
        except ImportError as exc:
            raise EngineUnavailableError(
                "camoufox package is not installed; install with `uv sync --extra camoufox`"
            ) from exc

        camoufox_kwargs: dict[str, Any] = {
            "headless": headless,
            "humanize": False,
        }
        if proxy_dict is not None:
            camoufox_kwargs["proxy"] = proxy_dict

        try:
            async with AsyncCamoufox(**camoufox_kwargs) as browser:
                context = await browser.new_context(**context_kwargs)
                if trace_path is not None:
                    trace_path.parent.mkdir(parents=True, exist_ok=True)
                    await context.tracing.start(screenshots=True, snapshots=True)
                page = await context.new_page()
                if timings is not None:
                    timings["launch_ms"] = (time.perf_counter() - t_launch_start) * 1000.0
                try:
                    yield BrowserSession(
                        engine=engine,
                        browser=browser,
                        context=context,
                        page=page,
                        har_path=har_path,
                        trace_path=trace_path,
                    )
                finally:
                    if trace_path is not None:
                        with contextlib.suppress(Exception):
                            await context.tracing.stop(path=str(trace_path))
                    with contextlib.suppress(Exception):
                        await context.close()
        except EngineUnavailableError:
            raise
        except Exception as exc:
            raise EngineUnavailableError(f"Failed to launch camoufox: {exc}") from exc
        return

    raise EngineUnavailableError(f"Unsupported engine: {engine}")
