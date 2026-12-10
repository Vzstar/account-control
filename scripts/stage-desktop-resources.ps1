<#
.SYNOPSIS
    Deterministically stages Windows x64 Tauri desktop runtime resources
    (signed portable Node.js, bundled Node/TS sidecar + native modules, and offline Noto Sans SC fonts)
    into crates/account-control-desktop/resources/runtime/ and optionally builds the NSIS installer.

.EXAMPLE
    powershell -ExecutionPolicy Bypass -File scripts/stage-desktop-resources.ps1
    powershell -ExecutionPolicy Bypass -File scripts/stage-desktop-resources.ps1 -FontDir C:\fonts\noto-sc -BuildNsis
#>
[CmdletBinding()]
param(
    [string]$NodeExePath = "",
    [string]$FontDir = "",
    [switch]$RebuildSidecar,
    [switch]$BuildNsis,
    [switch]$AllowUnsignedNode,
    [switch]$AllowMissingFonts
)

Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"

$RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
$DesktopCrateDir = Join-Path $RepoRoot "crates\account-control-desktop"
$RuntimeRoot = Join-Path $DesktopCrateDir "resources\runtime"
$StagedNodeDir = Join-Path $RuntimeRoot "node"
$StagedSidecarDir = Join-Path $RuntimeRoot "sidecar"
$StagedSidecarNodeModules = Join-Path $StagedSidecarDir "node_modules"
$StagedFontsDir = Join-Path $RuntimeRoot "fonts"
$WebDir = Join-Path $RepoRoot "web"
$SidecarPkgDir = Join-Path $WebDir "packages\sidecar"
$CardRendererPkgDir = Join-Path $WebDir "packages\card-renderer"
$SidecarBundlePath = Join-Path $SidecarPkgDir "dist\sidecar.cjs"

function Write-Section([string]$Title) {
    Write-Host ""
    Write-Host "=== $Title ===" -ForegroundColor Cyan
}

function Format-MiB([long]$Bytes) {
    return ("{0:N2} MiB" -f ($Bytes / 1MB))
}

function Copy-FilteredDirectory {
    param(
        [Parameter(Mandatory = $true)][string]$SourceDir,
        [Parameter(Mandatory = $true)][string]$DestDir
    )

    $excludedDirPattern = '(^|\\)(\.local-browsers|chromium(-\d+)?|firefox(-\d+)?|webkit(-\d+)?|ffmpeg(-\d+)?|winldd(-\d+)?)(\\|$)'
    New-Item -ItemType Directory -Force -Path $DestDir | Out-Null

    $resolvedSource = (Resolve-Path $SourceDir).Path.TrimEnd('\')
    $files = Get-ChildItem -Path $resolvedSource -Recurse -File
    foreach ($file in $files) {
        $relative = $file.FullName.Substring($resolvedSource.Length).TrimStart('\')
        if ($relative -match $excludedDirPattern) {
            continue
        }
        $targetPath = Join-Path $DestDir $relative
        $targetParent = Split-Path -Parent $targetPath
        if (-not (Test-Path $targetParent)) {
            New-Item -ItemType Directory -Force -Path $targetParent | Out-Null
        }
        Copy-Item -Path $file.FullName -Destination $targetPath -Force
    }
}

function Resolve-NodePackageDir {
    param(
        [Parameter(Mandatory = $true)][string]$NodeBinary,
        [Parameter(Mandatory = $true)][string]$PackageName,
        [Parameter(Mandatory = $true)][string[]]$SearchDirs
    )

    $script = 'const path = require("path"); console.log(path.dirname(require.resolve(process.argv[1] + "/package.json", { paths: process.argv.slice(2) })));'
    $script = $script.Replace('"', "'")
    $prevErr = $ErrorActionPreference
    $ErrorActionPreference = "Continue"
    $output = & $NodeBinary -e $script $PackageName @SearchDirs 2>&1
    $exitCode = $LASTEXITCODE
    $ErrorActionPreference = $prevErr
    if ($exitCode -ne 0) {
        throw "Failed to resolve Node package '$PackageName': $($output -join ' ')"
    }
    return ($output | Select-Object -Last 1).ToString().Trim()
}

function Try-CopyFontPairFromDir {
    param(
        [Parameter(Mandatory = $true)][string]$CandidateDir,
        [Parameter(Mandatory = $true)][string]$DestFontsDir
    )

    if (-not (Test-Path $CandidateDir)) {
        return $null
    }

    $pairs = @(
        @("NotoSansSC-Regular.otf", "NotoSansSC-Bold.otf"),
        @("NotoSansSC-Regular.ttf", "NotoSansSC-Bold.ttf")
    )

    foreach ($pair in $pairs) {
        $regPath = Join-Path $CandidateDir $pair[0]
        $boldPath = Join-Path $CandidateDir $pair[1]
        if ((Test-Path $regPath) -and (Test-Path $boldPath)) {
            Copy-Item -Path $regPath -Destination (Join-Path $DestFontsDir $pair[0]) -Force
            Copy-Item -Path $boldPath -Destination (Join-Path $DestFontsDir $pair[1]) -Force
            return [pscustomobject]@{
                Source  = $CandidateDir
                Regular = $pair[0]
                Bold    = $pair[1]
            }
        }
    }

    return $null
}

function Try-ExtractFontsFromDockerImage {
    param(
        [Parameter(Mandatory = $true)][string]$ImageName,
        [Parameter(Mandatory = $true)][string]$DestFontsDir
    )

    $dockerCmd = Get-Command docker -ErrorAction SilentlyContinue
    if (-not $dockerCmd) {
        return $null
    }

    $prevErr = $ErrorActionPreference
    $ErrorActionPreference = "Continue"
    & docker image inspect $ImageName *> $null
    $inspectExit = $LASTEXITCODE
    $ErrorActionPreference = $prevErr
    if ($inspectExit -ne 0) {
        return $null
    }

    $containerId = ""
    try {
        $containerId = (& docker create $ImageName).Trim()
        if ($LASTEXITCODE -ne 0 -or [string]::IsNullOrWhiteSpace($containerId)) {
            return $null
        }

        $candidatePaths = @(
            "/usr/share/fonts/opentype/noto",
            "/usr/share/fonts/truetype/noto",
            "/usr/share/fonts/noto-cjk",
            "/app/web/packages/sidecar/fonts"
        )
        $tempDir = Join-Path ([System.IO.Path]::GetTempPath()) ("ac-fonts-" + [System.Guid]::NewGuid().ToString("N"))
        New-Item -ItemType Directory -Force -Path $tempDir | Out-Null

        try {
            foreach ($containerPath in $candidatePaths) {
                $targetSub = Join-Path $tempDir ([System.Guid]::NewGuid().ToString("N"))
                $prevErr = $ErrorActionPreference
                $ErrorActionPreference = "Continue"
                & docker cp "${containerId}:${containerPath}" $targetSub *> $null
                $cpExit = $LASTEXITCODE
                $ErrorActionPreference = $prevErr
                if ($cpExit -eq 0) {
                    $found = Try-CopyFontPairFromDir -CandidateDir $targetSub -DestFontsDir $DestFontsDir
                    if ($null -ne $found) {
                        $found.Source = "docker://${ImageName}${containerPath}"
                        return $found
                    }
                }
            }
        } finally {
            Remove-Item -Path $tempDir -Recurse -Force -ErrorAction SilentlyContinue
        }
    } finally {
        if (-not [string]::IsNullOrWhiteSpace($containerId)) {
            & docker rm -f $containerId *> $null
        }
    }

    return $null
}

Write-Section "1. Preparing deterministic staging directory"
New-Item -ItemType Directory -Force -Path $RuntimeRoot | Out-Null
foreach ($sub in @($StagedNodeDir, $StagedSidecarDir, $StagedFontsDir)) {
    if (Test-Path $sub) {
        Remove-Item -Path $sub -Recurse -Force
    }
    New-Item -ItemType Directory -Force -Path $sub | Out-Null
}
New-Item -ItemType Directory -Force -Path $StagedSidecarNodeModules | Out-Null

Write-Section "2. Staging portable Windows Node.js runtime"
if ([string]::IsNullOrWhiteSpace($NodeExePath)) {
    $nodeCmd = Get-Command node -ErrorAction SilentlyContinue
    if (-not $nodeCmd) {
        throw "node.exe was not found on PATH. Supply -NodeExePath explicitly."
    }
    $NodeExePath = $nodeCmd.Source
}
if (-not (Test-Path $NodeExePath)) {
    throw "Specified Node.js executable does not exist: $NodeExePath"
}

$stagedNodeExe = Join-Path $StagedNodeDir "node.exe"
Copy-Item -Path $NodeExePath -Destination $stagedNodeExe -Force
$nodeVersion = (& $stagedNodeExe --version).Trim()
$sig = Get-AuthenticodeSignature -FilePath $stagedNodeExe
$signerSubject = if ($null -ne $sig.SignerCertificate) { $sig.SignerCertificate.Subject } else { "<none>" }

Write-Host "  Source:     $NodeExePath"
Write-Host "  Version:    $nodeVersion"
Write-Host "  Signature:  $($sig.Status) ($($sig.StatusMessage))"
Write-Host "  Signer:     $signerSubject"

if ($sig.Status -ne "Valid") {
    if (-not $AllowUnsignedNode) {
        throw "Portable node.exe failed Authenticode signature verification (status=$($sig.Status)). Use an official signed Node.js x64 binary, or pass -AllowUnsignedNode for local dev only."
    }
    Write-Warning "Proceeding with non-Valid Node.js signature due to -AllowUnsignedNode."
}

Write-Section "3. Staging unified Node/TS sidecar & native modules"
if ($RebuildSidecar -or (-not (Test-Path $SidecarBundlePath))) {
    Write-Host "  Building @account-control/sidecar..."
    & pnpm --dir $WebDir --filter "@account-control/sidecar" build
    if ($LASTEXITCODE -ne 0) {
        throw "Failed to build @account-control/sidecar."
    }
}
if (-not (Test-Path $SidecarBundlePath)) {
    throw "Bundled sidecar entry not found at $SidecarBundlePath"
}

$stagedSidecarEntry = Join-Path $StagedSidecarDir "sidecar.cjs"
Copy-Item -Path $SidecarBundlePath -Destination $stagedSidecarEntry -Force

$playwrightDir = Resolve-NodePackageDir -NodeBinary $stagedNodeExe -PackageName "playwright-core" -SearchDirs @($SidecarPkgDir, $WebDir)
$resvgDir = Resolve-NodePackageDir -NodeBinary $stagedNodeExe -PackageName "@resvg/resvg-js" -SearchDirs @($CardRendererPkgDir, $SidecarPkgDir, $WebDir)
$resvgWinDir = Resolve-NodePackageDir -NodeBinary $stagedNodeExe -PackageName "@resvg/resvg-js-win32-x64-msvc" -SearchDirs @($resvgDir, $CardRendererPkgDir, $WebDir)

Copy-FilteredDirectory -SourceDir $playwrightDir -DestDir (Join-Path $StagedSidecarNodeModules "playwright-core")
Copy-FilteredDirectory -SourceDir $resvgDir -DestDir (Join-Path $StagedSidecarNodeModules "@resvg\resvg-js")
Copy-FilteredDirectory -SourceDir $resvgWinDir -DestDir (Join-Path $StagedSidecarNodeModules "@resvg\resvg-js-win32-x64-msvc")

Write-Host "  Staged sidecar.cjs + playwright-core + @resvg/resvg-js + @resvg/resvg-js-win32-x64-msvc"

Write-Host "  Verifying offline module resolution using staged portable node.exe..."
$verifyJs = "const { Resvg } = require('@resvg/resvg-js'); const pw = require('playwright-core'); if (typeof Resvg !== 'function' || !pw.chromium) { process.exit(2); } console.log('OK: resvg=' + typeof Resvg + ', playwright-core=' + typeof pw.chromium.connectOverCDP);"
Push-Location $StagedSidecarDir
try {
    $verifyOut = & $stagedNodeExe -e $verifyJs 2>&1
    if ($LASTEXITCODE -ne 0) {
        throw "Staged sidecar module smoke check failed: $verifyOut"
    }
    Write-Host "  $verifyOut" -ForegroundColor Green
} finally {
    Pop-Location
}

Write-Section "4. Staging offline Noto Sans SC fonts"
$stagedFonts = $null
$fontSearchDirs = @()
if (-not [string]::IsNullOrWhiteSpace($FontDir)) {
    $fontSearchDirs += $FontDir
}
$fontSearchDirs += @(
    (Join-Path $SidecarPkgDir "fonts"),
    (Join-Path $SidecarPkgDir "dist\fonts"),
    (Join-Path $CardRendererPkgDir "fonts"),
    "C:\Windows\Fonts"
)

foreach ($dir in $fontSearchDirs) {
    $stagedFonts = Try-CopyFontPairFromDir -CandidateDir $dir -DestFontsDir $StagedFontsDir
    if ($null -ne $stagedFonts) {
        break
    }
}

if ($null -eq $stagedFonts) {
    $stagedFonts = Try-ExtractFontsFromDockerImage -ImageName "account-control-backend" -DestFontsDir $StagedFontsDir
}

if ($null -ne $stagedFonts) {
    Write-Host "  Source:  $($stagedFonts.Source)"
    Write-Host "  Files:   $($stagedFonts.Regular), $($stagedFonts.Bold)" -ForegroundColor Green
} else {
    $fontHelp = @(
        "Offline Noto Sans SC static fonts (NotoSansSC-Regular.otf + NotoSansSC-Bold.otf, or .ttf equivalents) were not found.",
        "Checked: $($fontSearchDirs -join '; ') and local Docker image 'account-control-backend'.",
        "To stage offline fonts:",
        "  1. Place NotoSansSC-Regular.otf and NotoSansSC-Bold.otf in web/packages/sidecar/fonts/ (or any folder).",
        "  2. Re-run: powershell -ExecutionPolicy Bypass -File scripts/stage-desktop-resources.ps1 -FontDir <path>",
        "  (Or pass -AllowMissingFonts for local non-release smoke staging only.)"
    ) -join [Environment]::NewLine
    if (-not $AllowMissingFonts) {
        throw $fontHelp
    }
    Write-Warning $fontHelp
}

Write-Section "5. Staged Resource Manifest & Hygiene Check"
$forbiddenBrowsers = Get-ChildItem -Path $RuntimeRoot -Recurse -ErrorAction SilentlyContinue | Where-Object {
    $_.Name -match '^(chrome|chromium|headless_shell|firefox|webkit)\.exe$' -or $_.Name -eq '.local-browsers'
}
if ($forbiddenBrowsers) {
    $badList = ($forbiddenBrowsers | Select-Object -ExpandProperty FullName) -join ", "
    throw "Refusing to bundle Chromium/browser binaries inside Tauri resources: $badList"
}

$nodeSize = (Get-ChildItem -Path $StagedNodeDir -Recurse -File | Measure-Object -Property Length -Sum).Sum
$sidecarSize = (Get-ChildItem -Path $StagedSidecarDir -Recurse -File | Measure-Object -Property Length -Sum).Sum
$fontsFiles = @(Get-ChildItem -Path $StagedFontsDir -Recurse -File -ErrorAction SilentlyContinue)
$fontsSize = if ($fontsFiles.Count -gt 0) { ($fontsFiles | Measure-Object -Property Length -Sum).Sum } else { 0 }
$totalSize = $nodeSize + $sidecarSize + $fontsSize

Write-Host ("  Portable Node:       {0,10}  (Authenticode: {1})" -f (Format-MiB $nodeSize), $sig.Status)
Write-Host ("  Sidecar + Modules:   {0,10}  (Chromium binaries: 0)" -f (Format-MiB $sidecarSize))
Write-Host ("  Offline CJK Fonts:   {0,10}  ({1} file(s))" -f (Format-MiB $fontsSize), $fontsFiles.Count)
Write-Host ("  ------------------------------------------------")
Write-Host ("  Total Staged Size:   {0,10}" -f (Format-MiB $totalSize)) -ForegroundColor Green

if ($BuildNsis) {
    Write-Section "6. Building Windows x64 NSIS Installer"
    $makensis = Get-Command makensis -ErrorAction SilentlyContinue
    if (-not $makensis) {
        foreach ($candidate in @(
            "$env:LOCALAPPDATA\tauri\NSIS\makensis.exe",
            "C:\Program Files (x86)\NSIS\makensis.exe",
            "C:\Program Files\NSIS\makensis.exe"
        )) {
            if (Test-Path $candidate) {
                $env:Path = "$(Split-Path -Parent $candidate);$env:Path"
                $makensis = Get-Command makensis -ErrorAction SilentlyContinue
                break
            }
        }
    }
    if ($makensis) {
        Write-Host "  Using NSIS: $($makensis.Source)"
    } else {
        Write-Host "  System makensis.exe not found; Tauri bundler will auto-download portable NSIS into %LOCALAPPDATA%\tauri\NSIS."
    }

    $winlibs = Get-ChildItem "$env:LOCALAPPDATA\Microsoft\WinGet\Packages\BrechtSanders.WinLibs*\mingw64\bin" -Directory -ErrorAction SilentlyContinue | Select-Object -First 1
    if ($winlibs) {
        $env:Path = "$env:USERPROFILE\.cargo\bin;$($winlibs.FullName);$env:Path"
    } else {
        $env:Path = "$env:USERPROFILE\.cargo\bin;$env:Path"
    }

    Write-Host "  Building Simplified Chinese operator console bundle..."
    & pnpm --dir $WebDir --filter "@account-control/console" build
    if ($LASTEXITCODE -ne 0) {
        throw "Failed to build @account-control/console."
    }

    $cargoTauriAvailable = $false
    $prevErr = $ErrorActionPreference
    $ErrorActionPreference = "Continue"
    & cargo tauri --version *> $null
    if ($LASTEXITCODE -eq 0) {
        $cargoTauriAvailable = $true
    }
    $ErrorActionPreference = $prevErr

    Push-Location $DesktopCrateDir
    try {
        if ($cargoTauriAvailable) {
            & cargo tauri build --bundles nsis
        } else {
            & pnpm --dir $WebDir dlx @tauri-apps/cli@2 build --bundles nsis
        }
        if ($LASTEXITCODE -ne 0) {
            throw "Tauri NSIS bundle build failed."
        }
    } finally {
        Pop-Location
    }
}
