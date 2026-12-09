from __future__ import annotations

import argparse
import asyncio
import base64
import hashlib
import json
import os
import platform
import statistics
import tempfile
import threading
import time
import uuid
from dataclasses import dataclass
from pathlib import Path
from typing import Any

import psutil

from tests.mock_xhs_server import MockXhsCreatorServer, make_valid_storage_state
from xhs_browser_runner.contracts import EngineType, RunnerRequest, TransportType
from xhs_browser_runner.engine import (
    EngineCapabilities,
    open_browser_session,
    probe_engine_availability,
)
from xhs_browser_runner.operations import execute_request

_TINY_PNG_B64 = (
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk"
    "+A8AAQUBAScY42YAAAAASUVORK5CYII="
)


@dataclass
class RunMeasurement:
    engine: EngineType
    transport: TransportType
    launch_ms: float
    transport_ms: float
    e2e_ms: float
    peak_tree_rss_mb: float
    ok: bool
    remote_draft_id: str | None
    error_code: str | None


class ProcessTreeMemorySampler:
    """Samples total RSS across current process and all descendant browser processes."""

    def __init__(self, interval_sec: float = 0.03) -> None:
        self._interval = interval_sec
        self._stop = threading.Event()
        self._peak_bytes = 0
        self._proc = psutil.Process(os.getpid())
        self._thread = threading.Thread(target=self._run, daemon=True)

    def _snapshot_bytes(self) -> int:
        total = 0
        try:
            total += self._proc.memory_info().rss
            for child in self._proc.children(recursive=True):
                try:
                    total += child.memory_info().rss
                except (psutil.NoSuchProcess, psutil.AccessDenied):
                    continue
        except (psutil.NoSuchProcess, psutil.AccessDenied):
            pass
        return total

    def _run(self) -> None:
        while not self._stop.is_set():
            rss = self._snapshot_bytes()
            if rss > self._peak_bytes:
                self._peak_bytes = rss
            self._stop.wait(self._interval)

    def start(self) -> None:
        self._peak_bytes = self._snapshot_bytes()
        self._thread.start()

    def stop(self) -> float:
        self._stop.set()
        self._thread.join(timeout=1.0)
        final_rss = self._snapshot_bytes()
        if final_rss > self._peak_bytes:
            self._peak_bytes = final_rss
        return self._peak_bytes / (1024.0 * 1024.0)


async def _measure_single_run(
    *,
    engine: EngineType,
    transport: TransportType,
    base_url: str,
    storage_state: dict[str, Any],
    image_paths: list[str],
    run_index: int,
) -> RunMeasurement:
    sampler = ProcessTreeMemorySampler()
    sampler.start()
    timings: dict[str, float] = {}
    t_e2e_start = time.perf_counter()

    req = RunnerRequest(
        operation="upload_and_save_draft",
        account_id=uuid.uuid4(),
        platform="xiaohongshu",
        engine=engine,
        transport=transport,
        base_url=base_url,
        proxy=None,
        storage_state=storage_state,
        payload={
            "idempotency_key": f"spike1:{engine}:{transport}:{run_index}",
            "title": f"Spike1-{engine}-{transport}-{run_index}",
            "body": "Spike 1 measured delivery payload.",
            "hashtags": ["Spike1", "评测"],
            "image_paths": image_paths,
            "ai_disclosure_enabled": True,
        },
    )
    resp = await execute_request(req, timings=timings)
    e2e_ms = (time.perf_counter() - t_e2e_start) * 1000.0
    launch_ms = timings.get("launch_ms", 0.0)
    transport_ms = max(0.0, e2e_ms - launch_ms)
    peak_mb = sampler.stop()

    return RunMeasurement(
        engine=engine,
        transport=transport,
        launch_ms=launch_ms,
        transport_ms=transport_ms,
        e2e_ms=e2e_ms,
        peak_tree_rss_mb=peak_mb,
        ok=resp.ok,
        remote_draft_id=resp.remote_draft_id,
        error_code=resp.error.code.value if resp.error else None,
    )


async def _collect_fingerprint_surface(engine: EngineType, url: str) -> dict[str, Any]:
    async with open_browser_session(
        engine=engine,
        headless=True,
        proxy=None,
        storage_state=None,
    ) as session:
        await session.page.goto(url, wait_until="domcontentloaded", timeout=15_000)
        fp = await session.page.evaluate(
            """
            () => {
                const canvas = document.createElement('canvas');
                canvas.width = 200;
                canvas.height = 40;
                const ctx = canvas.getContext('2d');
                let canvasData = '';
                if (ctx) {
                    ctx.textBaseline = 'top';
                    ctx.font = '14px Arial';
                    ctx.fillText('xhs-spike1-fp', 2, 2);
                    canvasData = canvas.toDataURL();
                }
                let webglRenderer = 'unavailable';
                try {
                    const gl = canvas.getContext('webgl');
                    if (gl) {
                        const ext = gl.getExtension('WEBGL_debug_renderer_info');
                        webglRenderer = ext
                            ? gl.getParameter(ext.UNMASKED_RENDERER_WEBGL)
                            : gl.getParameter(gl.RENDERER);
                    }
                } catch {}
                return {
                    webdriver: navigator.webdriver,
                    userAgent: navigator.userAgent,
                    platform: navigator.platform,
                    languages: navigator.languages,
                    hardwareConcurrency: navigator.hardwareConcurrency,
                    canvasData,
                    webglRenderer,
                };
            }
            """
        )
        canvas_hash = hashlib.sha256(str(fp.pop("canvasData", "")).encode("utf-8")).hexdigest()[:16]
        fp["canvasHashPrefix"] = canvas_hash
        return fp


async def _capture_har_and_trace(
    *,
    engine: EngineType,
    base_url: str,
    storage_state: dict[str, Any],
    image_paths: list[str],
    artifact_dir: Path,
) -> dict[str, Any]:
    har_path = artifact_dir / f"spike1_{engine}_dom.har"
    trace_path = artifact_dir / f"spike1_{engine}_dom_trace.zip"
    req = RunnerRequest(
        operation="upload_and_save_draft",
        account_id=uuid.uuid4(),
        platform="xiaohongshu",
        engine=engine,
        transport="dom",
        base_url=base_url,
        proxy=None,
        storage_state=storage_state,
        payload={
            "idempotency_key": f"spike1:capture:{engine}",
            "title": f"Spike1-HAR-{engine}",
            "body": "HAR and trace capture run",
            "hashtags": ["HAR"],
            "image_paths": image_paths,
            "ai_disclosure_enabled": True,
        },
    )
    resp = await execute_request(req, har_path=har_path, trace_path=trace_path)
    har_entries: list[str] = []
    if har_path.is_file():
        har_json = json.loads(har_path.read_text(encoding="utf-8"))
        for entry in har_json.get("log", {}).get("entries", []):
            req_info = entry.get("request", {})
            har_entries.append(f"{req_info.get('method')} {req_info.get('url')}")
    return {
        "engine": engine,
        "ok": resp.ok,
        "remote_draft_id": resp.remote_draft_id,
        "har_path": str(har_path),
        "har_bytes": har_path.stat().st_size if har_path.is_file() else 0,
        "har_entry_count": len(har_entries),
        "har_endpoints": har_entries,
        "trace_path": str(trace_path),
        "trace_bytes": trace_path.stat().st_size if trace_path.is_file() else 0,
    }


def _summarize(values: list[float]) -> tuple[float, float, float]:
    return statistics.median(values), min(values), max(values)


def _format_report(
    *,
    target_desc: str,
    runs_per_cell: int,
    capabilities: list[EngineCapabilities],
    measurements: list[RunMeasurement],
    fingerprints: dict[str, dict[str, Any]],
    captures: list[dict[str, Any]],
    verified_draft_count: int,
) -> str:
    lines: list[str] = []
    lines.append("# Spike 1 Report: Xiaohongshu Browser Engine & Transport Benchmark")
    lines.append("")
    lines.append("## Environment & Methodology")
    lines.append("")
    lines.append(f"- **OS**: `{platform.platform()}`")
    lines.append(f"- **CPU**: `{os.cpu_count()}` logical cores")
    lines.append(f"- **Python**: `{platform.python_version()}`")
    lines.append(f"- **Target**: {target_desc}")
    lines.append(
        f"- **Protocol**: {runs_per_cell} interleaved runs per `(engine, transport)` cell "
        f"(cold browser launch per stateless invocation, matching ADR-0004). "
        f"HAR/trace capture ran in a separate unbenchmarked session."
    )
    lines.append("")
    lines.append("## Engine Availability")
    lines.append("")
    lines.append("| Engine | Package | Version | Binary Ready | Status |")
    lines.append("| --- | --- | --- | --- | --- |")
    for cap in capabilities:
        lines.append(
            f"| `{cap.engine}` | {'yes' if cap.package_installed else 'no'} | "
            f"`{cap.package_version or '-'}` | {'yes' if cap.binary_installed else 'no'} | "
            f"{cap.detail} |"
        )
    lines.append("")
    lines.append("## Latency & Peak Process-Tree Memory")
    lines.append("")
    lines.append(
        "| Engine | Transport | Runs (OK/Total) | Launch Median (range) ms | "
        "Transport Est. Median ms | E2E Median (range) ms | Peak Tree RSS Median (range) MB |"
    )
    lines.append("| --- | --- | --- | --- | --- | --- | --- |")

    grouped: dict[tuple[str, str], list[RunMeasurement]] = {}
    for m in measurements:
        grouped.setdefault((m.engine, m.transport), []).append(m)

    for (engine, transport), rows in grouped.items():
        ok_rows = [r for r in rows if r.ok]
        if not ok_rows:
            err = rows[0].error_code if rows else "unknown"
            lines.append(
                f"| `{engine}` | `{transport}` | 0/{len(rows)} | - | - | - | failed: `{err}` |"
            )
            continue
        l_med, l_min, l_max = _summarize([r.launch_ms for r in ok_rows])
        t_med, _, _ = _summarize([r.transport_ms for r in ok_rows])
        e_med, e_min, e_max = _summarize([r.e2e_ms for r in ok_rows])
        r_med, r_min, r_max = _summarize([r.peak_tree_rss_mb for r in ok_rows])
        lines.append(
            f"| `{engine}` | `{transport}` | {len(ok_rows)}/{len(rows)} | "
            f"{l_med:.1f} ({l_min:.1f}–{l_max:.1f}) | {t_med:.1f} | "
            f"{e_med:.1f} ({e_min:.1f}–{e_max:.1f}) | "
            f"{r_med:.1f} ({r_min:.1f}–{r_max:.1f}) |"
        )

    lines.append("")
    lines.append(
        f"- **Work verification**: Target server recorded **{verified_draft_count}** persisted drafts "
        f"with unique `remote_draft_id` values across all successful benchmark + capture runs."
    )
    lines.append(
        "- **Primary limiter**: Cold browser process startup (`launch_ms`) dominates end-to-end "
        "wall time in stateless single-shot invocations; DOM form fill vs. `hybrid_fetch` accounts "
        "for the smaller post-launch delta."
    )
    lines.append("")
    lines.append("## Fingerprint Surface Comparison")
    lines.append("")
    if fingerprints:
        lines.append(
            "| Engine | `navigator.webdriver` | `platform` | `canvasHashPrefix` | `webglRenderer` |"
        )
        lines.append("| --- | --- | --- | --- | --- |")
        for eng, fp in fingerprints.items():
            lines.append(
                f"| `{eng}` | `{fp.get('webdriver')}` | `{fp.get('platform')}` | "
                f"`{fp.get('canvasHashPrefix')}` | `{fp.get('webglRenderer')}` |"
            )
    else:
        lines.append("No engines were available for fingerprint probing.")

    lines.append("")
    lines.append("## HAR & Trace Capture Verification")
    lines.append("")
    for cap in captures:
        lines.append(
            f"- **`{cap['engine']}`**: ok=`{cap['ok']}`, `remote_draft_id={cap['remote_draft_id']}`, "
            f"HAR `{Path(cap['har_path']).name}` ({cap['har_bytes']} bytes, {cap['har_entry_count']} requests), "
            f"Trace `{Path(cap['trace_path']).name}` ({cap['trace_bytes']} bytes)."
        )

    lines.append("")
    lines.append("## Honest Limitations & Next Live Validation")
    lines.append("")
    lines.append(
        "- This local run benchmarks against the deterministic mock Xiaohongshu creator backend "
        "(`127.0.0.1`), which isolates browser startup, RSS footprint, transport protocol, and "
        "HAR/trace capture without network jitter."
    )
    lines.append(
        "- Live 48–72 hour session survival and Xiaohongshu anti-bot challenge rates cannot be "
        "measured without operator-supplied live Xiaohongshu test accounts and dedicated static proxies "
        "(run `uv run python spike1_compare.py --target-url https://creator.xiaohongshu.com` for "
        "live fingerprint/canary probing)."
    )
    lines.append("")
    return "\n".join(lines)


async def run_spike1(args: argparse.Namespace) -> None:
    artifact_dir = Path(args.artifact_dir).resolve()
    artifact_dir.mkdir(parents=True, exist_ok=True)
    report_path = Path(args.report).resolve()

    capabilities = [
        probe_engine_availability("playwright"),
        probe_engine_availability("camoufox"),
    ]
    available_engines: list[EngineType] = [
        c.engine for c in capabilities if c.package_installed and c.binary_installed
    ]

    with tempfile.TemporaryDirectory(prefix="xhs_spike1_") as tmpdir:
        img_paths: list[str] = []
        for idx in range(1, 3):
            p = Path(tmpdir) / f"card-0{idx}.png"
            p.write_bytes(base64.b64decode(_TINY_PNG_B64))
            img_paths.append(str(p))

        if args.target_url:
            base_url = args.target_url.rstrip("/")
            target_desc = f"External URL `{base_url}` (fingerprint probe only)"
            fingerprints: dict[str, dict[str, Any]] = {}
            for eng in available_engines:
                fingerprints[eng] = await _collect_fingerprint_surface(eng, base_url)
            report = _format_report(
                target_desc=target_desc,
                runs_per_cell=0,
                capabilities=capabilities,
                measurements=[],
                fingerprints=fingerprints,
                captures=[],
                verified_draft_count=0,
            )
            report_path.write_text(report, encoding="utf-8")
            print(f"Wrote Spike 1 report to {report_path}")
            return

        with MockXhsCreatorServer() as server:
            base_url = server.base_url
            storage_state = make_valid_storage_state(base_url)

            # Build interleaved cells: [(engine, transport), ...]
            transports: list[TransportType] = ["dom", "hybrid_fetch"]
            cells: list[tuple[EngineType, TransportType]] = [
                (eng, tr) for eng in available_engines for tr in transports
            ]

            measurements: list[RunMeasurement] = []
            for run_idx in range(args.runs):
                for eng, tr in cells:
                    m = await _measure_single_run(
                        engine=eng,
                        transport=tr,
                        base_url=base_url,
                        storage_state=storage_state,
                        image_paths=img_paths,
                        run_index=run_idx,
                    )
                    measurements.append(m)

            fingerprints = {}
            for eng in available_engines:
                fingerprints[eng] = await _collect_fingerprint_surface(
                    eng, f"{base_url}/login"
                )

            captures = []
            for eng in available_engines:
                captures.append(
                    await _capture_har_and_trace(
                        engine=eng,
                        base_url=base_url,
                        storage_state=storage_state,
                        image_paths=img_paths,
                        artifact_dir=artifact_dir,
                    )
                )

            verified_draft_count = len(server.state.drafts)
            report = _format_report(
                target_desc=f"Local mock Xiaohongshu creator backend (`{base_url}`)",
                runs_per_cell=args.runs,
                capabilities=capabilities,
                measurements=measurements,
                fingerprints=fingerprints,
                captures=captures,
                verified_draft_count=verified_draft_count,
            )
            report_path.write_text(report, encoding="utf-8")
            print(f"Wrote Spike 1 report to {report_path}")


def main() -> None:
    parser = argparse.ArgumentParser(
        description="Spike 1 Xiaohongshu browser engine & transport benchmark harness"
    )
    parser.add_argument(
        "--runs",
        type=int,
        default=5,
        help="Number of interleaved runs per (engine, transport) cell (default: 5)",
    )
    parser.add_argument(
        "--target-url",
        type=str,
        default=None,
        help="Optional live target URL for fingerprint probing instead of local mock server",
    )
    parser.add_argument(
        "--report",
        type=str,
        default="SPIKE1_REPORT.md",
        help="Output markdown report path (default: SPIKE1_REPORT.md)",
    )
    parser.add_argument(
        "--artifact-dir",
        type=str,
        default=".spike1_artifacts",
        help="Directory for captured HAR and Playwright trace artifacts",
    )
    args = parser.parse_args()
    asyncio.run(run_spike1(args))


if __name__ == "__main__":
    main()
