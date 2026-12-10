#!/usr/bin/env python3
"""Mechanical architecture, cross-language wire contract, and hygiene linter.

Enforces Rust/TypeScript contract parity, stateless sidecar boundaries,
pure declarative AdapterPack hygiene, secret hygiene, and security ratchets.
"""

from __future__ import annotations

import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
ERRORS: list[str] = []


def fail(msg: str) -> None:
    ERRORS.append(msg)


def camel_to_snake(name: str) -> str:
    return re.sub(r"(?<!^)(?=[A-Z])", "_", name).lower()


def extract_rust_enum_variants(src: str, enum_name: str) -> set[str]:
    pattern = rf"pub enum {re.escape(enum_name)}\s*\{{([^}}]+)\}}"
    match = re.search(pattern, src, re.DOTALL)
    if not match:
        fail(f"Rust enum {enum_name} not found in domain.rs")
        return set()
    body = re.sub(r"//.*", "", match.group(1))
    body = re.sub(r"#\[[^\]]+\]", "", body)
    variants = re.findall(r"^\s*([A-Z][A-Za-z0-9_]*)\s*,", body, re.MULTILINE)
    return {camel_to_snake(v) for v in variants}


def extract_ts_union_literals(src: str, type_name: str) -> set[str]:
    pattern = rf"export type {re.escape(type_name)}\s*=\s*([^;]+);"
    match = re.search(pattern, src, re.DOTALL)
    if not match:
        fail(f"TS union type {type_name} not found in shared-types/src/index.ts")
        return set()
    return set(re.findall(r"'([^']+)'", match.group(1)))


def check_no_legacy_python_runner() -> None:
    legacy_dir = ROOT / "runners/xhs-browser"
    if legacy_dir.exists():
        fail("Legacy Python browser runner runners/xhs-browser must be removed (ADR-0007)")


def check_cross_language_contracts() -> None:
    rust_domain = (ROOT / "crates/account-control-core/src/domain.rs").read_text(encoding="utf-8")
    ts_shared = (ROOT / "web/packages/shared-types/src/index.ts").read_text(encoding="utf-8")

    rust_ts_enums = [
        "Platform",
        "ExecutionBackend",
        "EnvironmentPreflightStatus",
        "PreflightSeverity",
        "AdapterPackStatus",
        "SettingsMode",
        "ChannelAccountStatus",
        "ProxyScheme",
        "BriefStatus",
        "VariantStatus",
        "DraftDeliveryStatus",
        "TemplateId",
        "CardKind",
        "BrowserOperation",
        "ReconcileStatus",
        "RunnerErrorCode",
    ]
    for name in rust_ts_enums:
        r_vals = extract_rust_enum_variants(rust_domain, name)
        t_vals = extract_ts_union_literals(ts_shared, name)
        if r_vals != t_vals:
            fail(f"Enum drift for {name}: Rust={sorted(r_vals)} vs TS={sorted(t_vals)}")


def check_safe_zone_and_canvas_parity() -> None:
    rust_gates = (ROOT / "crates/account-control-core/src/gates.rs").read_text(encoding="utf-8")
    ts_shared = (ROOT / "web/packages/shared-types/src/index.ts").read_text(encoding="utf-8")

    r_w = re.search(r"pub const XHS_CARD_WIDTH:\s*u32\s*=\s*(\d+);", rust_gates)
    r_h = re.search(r"pub const XHS_CARD_HEIGHT:\s*u32\s*=\s*(\d+);", rust_gates)
    t_w = re.search(r"XHS_CANVAS\s*=\s*\{[^}]*width:\s*(\d+)", ts_shared, re.DOTALL)
    t_h = re.search(r"XHS_CANVAS\s*=\s*\{[^}]*height:\s*(\d+)", ts_shared, re.DOTALL)

    if not (r_w and r_h and t_w and t_h):
        fail("Unable to parse XHS canvas dimensions across Rust gates.rs and TS shared-types")
    elif (int(r_w.group(1)), int(r_h.group(1))) != (int(t_w.group(1)), int(t_h.group(1))):
        fail(
            f"XHS canvas dimension drift: Rust={r_w.group(1)}x{r_h.group(1)} "
            f"vs TS={t_w.group(1)}x{t_h.group(1)}"
        )

    expected_safe_zone = {"left": 64, "top": 110, "right": 960, "bottom": 1220}
    sz_block = re.search(r"XHS_SAFE_ZONE\s*=\s*\{([^}]+)\}", ts_shared, re.DOTALL)
    if not sz_block:
        fail("XHS_SAFE_ZONE missing from shared-types/src/index.ts")
    else:
        for key, expected in expected_safe_zone.items():
            m = re.search(rf"{key}:\s*(\d+)", sz_block.group(1))
            if not m or int(m.group(1)) != expected:
                fail(f"XHS_SAFE_ZONE.{key} expected {expected}, got {m.group(1) if m else 'missing'}")


def check_http_api_route_parity() -> None:
    rust_api = (ROOT / "crates/account-control-core/src/api.rs").read_text(encoding="utf-8")
    ts_client = (ROOT / "web/packages/console/src/api/client.ts").read_text(encoding="utf-8")

    raw_backend_routes = re.findall(r'\.route\(\s*"(/api/v1/[^"]+)"', rust_api)
    backend_patterns = {
        re.sub(r"\{[^}]+\}", "{param}", r.removeprefix("/api/v1"))
        for r in raw_backend_routes
    }

    client_paths: set[str] = set()
    for m in re.finditer(r"requestJson(?:<[^>]+>)?\(\s*(['`])(/[^'`]+)\1", ts_client):
        norm = re.sub(r"\$\{[^}]+\}", "{param}", m.group(2))
        client_paths.add(norm)
    for m in re.finditer(r"`\$\{API_BASE\}(/[^`]+)`", ts_client):
        norm = re.sub(r"\$\{[^}]+\}", "{param}", m.group(1))
        client_paths.add(norm)

    missing_on_backend = sorted(client_paths - backend_patterns)
    if missing_on_backend:
        fail(f"Console client calls routes missing in Rust api.rs: {missing_on_backend}")


def check_thin_runner_statelessness() -> None:
    forbidden_patterns = [
        (r"\bACCOUNT_CONTROL_MASTER_KEY\b", "thin runner must never access AEAD master key"),
        (r"\b(?:sqlite3|better-sqlite3|rusqlite|sqlalchemy|prisma)\b", "thin runner must remain stateless without DB access"),
        (r"\beval\s*\(", "sidecar must never execute dynamic eval() (ADR-0009)"),
        (r"\bnew\s+Function\s*\(", "sidecar must never execute dynamic Function() (ADR-0009)"),
    ]
    runner_dirs = [
        ROOT / "web/packages/card-renderer/src",
        ROOT / "web/packages/sidecar/src",
    ]
    for rdir in runner_dirs:
        if not rdir.exists():
            fail(f"Required thin runner source directory missing: {rdir.relative_to(ROOT).as_posix()}")
            continue
        for file in rdir.rglob("*"):
            if file.suffix not in {".ts", ".js", ".py"}:
                continue
            text = file.read_text(encoding="utf-8")
            for pattern, reason in forbidden_patterns:
                if re.search(pattern, text):
                    fail(f"{file.relative_to(ROOT).as_posix()}: {reason}")


def check_resvg_perf_guard() -> None:
    renderer_ts = (ROOT / "web/packages/card-renderer/src/renderer.ts").read_text(encoding="utf-8")
    if not re.search(r"loadSystemFonts:\s*false", renderer_ts):
        fail("card-renderer/src/renderer.ts must set resvg font.loadSystemFonts: false (Spike 3 perf guard)")


def check_secret_hygiene() -> None:
    gitignore = (ROOT / ".gitignore").read_text(encoding="utf-8")
    for required in (".env", "data/", "*.db", "*.key"):
        if required not in gitignore.splitlines():
            fail(f".gitignore must exclude '{required}' (ADR-0005)")

    res = subprocess.run(
        ["git", "ls-files"],
        cwd=ROOT,
        capture_output=True,
        text=True,
        check=False,
    )
    if res.returncode == 0:
        for tracked in res.stdout.splitlines():
            name = Path(tracked).name
            if name == ".env" or name.endswith((".db", ".key")):
                fail(f"Sensitive runtime artifact must not be tracked in git: {tracked}")


def check_domain_vocabulary_guard() -> None:
    avoided_type_names = {
        "SubAccount",
        "IpPool",
        "MasterDraft",
        "PlagiarismCheck",
        "ApprovalPopup",
        "HealthCheck",
        "Heartbeat",
        "PreflightCheckRequest",
        "PreflightCheckResult",
        "PreflightCheckResponse",
        "AccountPreflightRequest",
    }
    rust_domain = (ROOT / "crates/account-control-core/src/domain.rs").read_text(encoding="utf-8")
    ts_shared = (ROOT / "web/packages/shared-types/src/index.ts").read_text(encoding="utf-8")

    rust_types = set(re.findall(r"pub (?:struct|enum)\s+([A-Z][A-Za-z0-9_]*)", rust_domain))
    ts_types = set(re.findall(r"export (?:interface|type)\s+([A-Z][A-Za-z0-9_]*)", ts_shared))

    bad_rust = sorted(rust_types & avoided_type_names)
    bad_ts = sorted(ts_types & avoided_type_names)
    if bad_rust:
        fail(f"Rust domain.rs defines avoided glossary type names: {bad_rust}")
    if bad_ts:
        fail(f"TS shared-types defines avoided glossary type names: {bad_ts}")


def check_recurring_failure_ratchets() -> None:
    store_rs = (ROOT / "crates/account-control-core/src/store.rs").read_text(encoding="utf-8")
    if re.search(r"\bconn\.transaction\(\s*\)", store_rs):
        fail("store.rs must use TransactionBehavior::Immediate (never deferred conn.transaction()) for write transactions")

    api_rs = (ROOT / "crates/account-control-core/src/api.rs").read_text(encoding="utf-8")
    if "canonicalize" not in api_rs or "starts_with" not in api_rs:
        fail("api.rs serve_media_file must enforce canonicalize directory containment (starts_with)")
    if re.search(r"!\s*bearer_ok\s*&&[^\n]*media", api_rs):
        fail("api.rs auth middleware must reject invalid Authorization header without falling back to ?token=")

    auth_rs_path = ROOT / "crates/account-control-core/src/auth.rs"
    if not auth_rs_path.exists():
        fail("crates/account-control-core/src/auth.rs missing (ADR-0008)")
    else:
        auth_rs = auth_rs_path.read_text(encoding="utf-8")
        if re.search(r"!\s*bearer_ok\s*&&[^\n]*media", auth_rs):
            fail("auth.rs must reject invalid Authorization header without falling back to ?token=")

    backend_dockerfile = ROOT / "docker/backend.Dockerfile"
    if backend_dockerfile.exists():
        df_text = backend_dockerfile.read_text(encoding="utf-8")
        if re.search(r"xargs[^\n]*curl", df_text):
            fail(
                "docker/backend.Dockerfile must not burst parallel xargs+curl apt downloads "
                "(causes recurring OpenSSL SSL_ERROR_SYSCALL under Docker Desktop proxy; use standard https apt-get install)"
            )
        if "https://${APT_MIRROR}" not in df_text and "https://deb.debian.org" not in df_text:
            fail(
                "docker/backend.Dockerfile must rewrite Debian apt sources to https:// "
                "(plain http:// stalls under local Docker proxy)"
            )
        if "ARG APT_MIRROR=mirrors.aliyun.com" in df_text:
            fail(
                "docker/backend.Dockerfile must default APT_MIRROR to deb.debian.org "
                "(mirrors.aliyun.com repeatedly triggers TLS resets under local proxy)"
            )
        if "COPY crates ./crates" not in df_text:
            fail(
                "docker/backend.Dockerfile must COPY full crates/ directory so multi-member Cargo workspace resolves cleanly"
            )

    sidecar_build_mjs = ROOT / "web/packages/sidecar/scripts/build.mjs"
    sidecar_pkg_json = ROOT / "web/packages/sidecar/package.json"
    if sidecar_build_mjs.exists() and sidecar_pkg_json.exists():
        import json

        ext_match = re.search(r"external:\s*\[([^\]]+)\]", sidecar_build_mjs.read_text(encoding="utf-8"))
        if ext_match:
            externals = set(re.findall(r"['\"]([^'\"]+)['\"]", ext_match.group(1)))
            deps = set(json.loads(sidecar_pkg_json.read_text(encoding="utf-8")).get("dependencies", {}).keys())
            missing_ext = sorted(externals - deps)
            if missing_ext:
                fail(
                    f"web/packages/sidecar/package.json dependencies missing esbuild externals (breaks pnpm strict resolution): {missing_ext}"
                )

    tauri_conf = ROOT / "crates/account-control-desktop/tauri.conf.json"
    desktop_runtime = ROOT / "crates/account-control-desktop/src/runtime.rs"
    if tauri_conf.exists() and desktop_runtime.exists():
        import json

        conf_data = json.loads(tauri_conf.read_text(encoding="utf-8"))
        resources = conf_data.get("bundle", {}).get("resources", [])
        runtime_src = desktop_runtime.read_text(encoding="utf-8")
        uses_nested_resources = any(
            isinstance(entry, str) and entry.replace("\\", "/").startswith("resources/runtime")
            for entry in (resources if isinstance(resources, list) else [])
        )
        if uses_nested_resources and '.join("resources").join("runtime")' not in runtime_src:
            fail(
                "crates/account-control-desktop/src/runtime.rs must probe <resource_dir>/resources/runtime "
                "to match Tauri v2 bundle.resources ('resources/runtime/**/*') layout"
            )
        if r'r"\\?\"' not in runtime_src:
            fail(
                "crates/account-control-desktop/src/runtime.rs must strip Windows verbatim \\\\?\\ path prefix "
                "(Node.js v24 fails with EISDIR on verbatim script paths)"
            )

    error_rs = (ROOT / "crates/account-control-core/src/error.rs").read_text(encoding="utf-8")
    if "tracing::error!" not in error_rs:
        fail("crates/account-control-core/src/error.rs IntoResponse must log 5xx API failures with tracing::error!")

    ai_router_rs = (ROOT / "crates/account-control-core/src/ai_router.rs").read_text(encoding="utf-8")
    if "local_char_ngram_embedding" not in ai_router_rs:
        fail(
            "crates/account-control-core/src/ai_router.rs must fall back to local_char_ngram_embedding "
            "when chat-only providers return 404/405/501 on /embeddings"
        )


def main() -> int:
    check_no_legacy_python_runner()
    check_cross_language_contracts()
    check_safe_zone_and_canvas_parity()
    check_http_api_route_parity()
    check_thin_runner_statelessness()
    check_resvg_perf_guard()
    check_secret_hygiene()
    check_domain_vocabulary_guard()
    check_recurring_failure_ratchets()

    if ERRORS:
        print("arch_lint FAILED:", file=sys.stderr)
        for err in ERRORS:
            print(f"  - {err}", file=sys.stderr)
        return 1

    print("arch_lint OK: all cross-language contracts, boundaries, and hygiene checks passed.")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
