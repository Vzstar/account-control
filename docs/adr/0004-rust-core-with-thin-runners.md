---
status: accepted
---

# Rust Core Backend with Stateless Thin Runners

We will build the sole business backend in Rust (owning the domain model, durable workflow state machine, scheduling, reconciliation, encrypted credential storage, OpenAI-compatible AI orchestration, local deduplication, and Web API) while delegating anti-detect browser execution and HTML/CSS media rendering to stateless thin runners invoked over strongly typed JSON contracts.

## Considered Options

- **Rust core + stateless thin runners + TypeScript Web UI (chosen)**: Combines Rust's type safety, predictable concurrency, and single-binary reliability for stateful orchestration with mature ecosystems where Rust lags—specifically Python for Camoufox/Playwright anti-detect automation and TypeScript/Node for HTML/CSS card templates (and future Remotion video rendering).
- **Pure Rust end-to-end**: Eliminates cross-runtime bridges, but forces reliance on community CDP crates (`chromiumoxide`) without native Camoufox/Playwright anti-detect maintenance, significantly raising detection and breakage risk on Xiaohongshu.
- **Python or TypeScript core backend**: Simplifies runtime count, but gives up the operator's preference for Rust as the primary backend language.

## Consequences

- Thin runners must remain strictly stateless and hold no business rules, retries, or persistence—all state transitions live in the Rust core.
- The local machine requires installing the Rust toolchain (`rustup`/`cargo`) alongside existing Python (`uv`) and Node (`pnpm`) runtimes during development.
- For third-party desktop distribution (see ADR-0006), thin runners must be bundled as self-contained sidecars or consolidated into managed runtimes shipped with the Tauri installer rather than requiring end users to install Python or Node.
