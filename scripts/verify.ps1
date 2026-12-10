$ErrorActionPreference = "Stop"

if (Test-Path "$env:USERPROFILE\.cargo\bin") {
    $env:Path = "$env:USERPROFILE\.cargo\bin;$env:Path"
}

$winlibs = Get-ChildItem "$env:LOCALAPPDATA\Microsoft\WinGet\Packages\BrechtSanders.WinLibs*\mingw64\bin" -Directory -ErrorAction SilentlyContinue | Select-Object -First 1
if ($winlibs) {
    $env:Path = "$($winlibs.FullName);$env:Path"
}

Write-Host "==> 1/4 Architecture & Cross-Language Contract Lint"
python scripts/arch_lint.py
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Write-Host "==> 2/4 Rust Clippy (-D warnings)"
cargo clippy --workspace --all-targets -- -D warnings
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Write-Host "==> 3/4 Rust Tests"
cargo test --workspace
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Write-Host "==> 4/4 Web Build, Typecheck & Tests"
pnpm --dir web build
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
pnpm --dir web typecheck
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
pnpm --dir web test
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Write-Host "ALL CHECKS PASSED."
