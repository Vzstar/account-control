# Spike 1 Report: Xiaohongshu Browser Engine & Transport Benchmark

## Environment & Methodology

- **OS**: `Windows-11-10.0.26200-SP0`
- **CPU**: `20` logical cores
- **Python**: `3.13.5`
- **Target**: Local mock Xiaohongshu creator backend (`http://127.0.0.1:49272`)
- **Protocol**: 5 interleaved runs per `(engine, transport)` cell (cold browser launch per stateless invocation, matching ADR-0004). HAR/trace capture ran in a separate unbenchmarked session.

## Engine Availability

| Engine | Package | Version | Binary Ready | Status |
| --- | --- | --- | --- | --- |
| `playwright` | yes | `1.62.0` | yes | ready (cached chromium-1161) |
| `camoufox` | yes | `0.5.9` | no | camoufox binary unavailable: official 158.0.1-beta.41, the browser this camoufox release pairs with, is not installed. Please run `camoufox fetch` to install. |

## Latency & Peak Process-Tree Memory

| Engine | Transport | Runs (OK/Total) | Launch Median (range) ms | Transport Est. Median ms | E2E Median (range) ms | Peak Tree RSS Median (range) MB |
| --- | --- | --- | --- | --- | --- | --- |
| `playwright` | `dom` | 5/5 | 987.8 (934.5–1035.8) | 895.3 | 1883.1 (1733.2–2006.7) | 622.0 (610.8–627.4) |
| `playwright` | `hybrid_fetch` | 5/5 | 961.6 (952.5–1122.6) | 572.5 | 1583.3 (1527.3–1652.3) | 583.7 (582.5–584.2) |

- **Work verification**: Target server recorded **11** persisted drafts with unique `remote_draft_id` values across all successful benchmark + capture runs.
- **Primary limiter**: Cold browser process startup (`launch_ms`) dominates end-to-end wall time in stateless single-shot invocations; DOM form fill vs. `hybrid_fetch` accounts for the smaller post-launch delta.

## Fingerprint Surface Comparison

| Engine | `navigator.webdriver` | `platform` | `canvasHashPrefix` | `webglRenderer` |
| --- | --- | --- | --- | --- |
| `playwright` | `False` | `Win32` | `b72b12284cbedc5e` | `unavailable` |

## HAR & Trace Capture Verification

- **`playwright`**: ok=`True`, `remote_draft_id=xhs_draft_0011`, HAR `spike1_playwright_dom.har` (12467 bytes, 4 requests), Trace `spike1_playwright_dom_trace.zip` (62563 bytes).

## Honest Limitations & Next Live Validation

- This local run benchmarks against the deterministic mock Xiaohongshu creator backend (`127.0.0.1`), which isolates browser startup, RSS footprint, transport protocol, and HAR/trace capture without network jitter.
- Live 48–72 hour session survival and Xiaohongshu anti-bot challenge rates cannot be measured without operator-supplied live Xiaohongshu test accounts and dedicated static proxies (run `uv run python spike1_compare.py --target-url https://creator.xiaohongshu.com` for live fingerprint/canary probing).
