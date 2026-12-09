---
status: accepted
---

# Tauri Desktop Client for Third-Party Distribution

Because this product is built for external, non-technical third-party operators rather than only self-hosted internal use, we will distribute it as a **Tauri desktop client** that embeds the existing Rust core backend and React console UI, paired with a lightweight cloud control plane limited to licensing, AI API quota relaying, and signed platform-selector hot-updates. This supersedes ADR-0001's self-managed local-only deployment posture while preserving local-first execution and credential custody on the operator's machine.

## Considered Options

- **Tauri desktop client + lightweight cloud control plane (chosen)**: Reuses the existing Rust core and React console with zero UI rewrite, eliminates Docker/CLI setup barriers for end users, lets operators solve QR logins and CAPTCHAs directly in native local Chrome/Edge windows, keeps sensitive creator cookies encrypted exclusively on the user's device, and avoids ~584 MB-per-browser cloud RAM costs (measured in Spike 1).
- **Self-hosted local Docker + Web console (ADR-0001 baseline)**: Viable for technical self-hosting and internal development/testing, but unacceptable onboarding friction for non-technical third-party customers (Docker Desktop, proxy config, `.env` master key management, and noVNC takeover latency).
- **Full cloud multi-tenant SaaS Web app**: Lowest install friction and strongest multi-user team collaboration, but requires centralized custody of customer creator cookies (high security and compliance liability), high per-seat cloud browser and residential proxy operating costs, and remote desktop streaming for CAPTCHA takeover before multi-platform demand is proven.

## Consequences

- **Zero host toolchain prerequisites for end users**: Thin runners (card rendering and browser automation) must be packaged as self-contained sidecars or consolidated into managed bundled runtimes inside the desktop installer rather than expecting customers to install Python (`uv`), Node (`pnpm`), or Docker.
- **System browser reuse**: The desktop client prefers the operator's locally installed Chrome or Edge for interactive login and `Account Quarantine` takeover to keep installer size small and native interaction latency near zero.
- **Automatic OS-keychain secret bootstrapping**: Per ADR-0005, the desktop client generates the 32-byte AEAD master key automatically on first launch and stores it in the OS credential store (Windows Credential Manager / macOS Keychain); environment-variable injection remains supported for development and CI.
- **Signed hot-updates for platform adapters**: To respond rapidly when Xiaohongshu or future platforms change creator-backend DOM selectors or endpoints without forcing full installer upgrades, selector/protocol packs must be delivered as signed remote config updates verified by the Rust core.
- **Docker retained for dev/verification only**: Existing Docker Compose and noVNC artifacts remain available for reproducible CI and developer verification, not as the primary end-user distribution channel.
- **Clean evolution path to hybrid SaaS**: If agency customers later require multi-user web collaboration and 24/7 cloud scheduling, the same React console can be hosted in the cloud while the desktop client acts as a local execution agent without rewriting core domain logic.
