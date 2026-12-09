# xhs-browser-runner

Stateless Python Xiaohongshu browser thin runner for Account Control (Phase 1, ADR-0004).

## Contract

Reads one UTF-8 JSON `RunnerRequest` object from `stdin` and writes one UTF-8 JSON `RunnerResponse` object to `stdout`, matching Section 2 of `contracts/contracts.md`. Always exits with status code `0` for structured responses (including domain errors).

## Commands

```powershell
# Install dependencies (including Playwright + optional Camoufox)
uv sync --extra dev --extra camoufox

# Run via script entrypoint or module entrypoint
uv run xhs-browser-runner < request.json
uv run python -m xhs_browser_runner < request.json

# Run full E2E & contract test suite
uv run pytest

# Run Spike 1 benchmark & HAR/trace capture
uv run python spike1_compare.py --runs 5 --report SPIKE1_REPORT.md
```
