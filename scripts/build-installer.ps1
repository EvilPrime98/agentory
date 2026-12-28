<#
.SYNOPSIS
    Build the Agentory Windows installer from the latest dev with Inno Setup.

.DESCRIPTION
    Always builds origin/dev, freshly fetched, whatever is checked out here. The sources go
    into a dedicated worktree (target\installer-src) with its own cargo target directory
    (target\installer), so the current branch and uncommitted changes are neither touched
    nor included. Fails if the fetch fails. Local commits not pushed to dev are not built.

    Mirrors packaging/stage.sh + the release workflow: builds the release binary with the
    `speech` feature (voice dictation) and stages it with the sherpa-onnx DLLs and Microsoft's
    ConPTY (scripts\fetch-conpty.ps1) into dist\Agentory\, then compiles
    packaging\windows\agentory.iss with ISCC.
    Output: dist\Agentory-Setup-<version>.exe

.PARAMETER Version
    Installer version. Defaults to the version in dev's Cargo.toml.

.PARAMETER SkipBuild
    Skip `cargo build --release` and reuse the binaries of the last installer build, which
    may be older than the fetched dev.

.PARAMETER IsccPath
    Path to ISCC.exe. Auto-detected (PATH, Program Files, per-user install) when omitted.

.EXAMPLE
    scripts\build-installer.ps1
    scripts\build-installer.ps1 -Version 0.2.0 -SkipBuild
#>
[CmdletBinding()]
param(
    [string]$Version,
    [switch]$SkipBuild,
    [string]$IsccPath
)

$ErrorActionPreference = 'Stop'

$Root   = Split-Path -Parent $PSScriptRoot
$Src    = Join-Path $Root 'target\installer-src'
$Target = Join-Path $Root 'target\installer'
$Stage  = Join-Path $Src 'dist\Agentory'
$Iss    = Join-Path $Src 'packaging\windows\agentory.iss'
$OutDir = Join-Path $Root 'dist'

function Invoke-Git {
    git @args
    if ($LASTEXITCODE -ne 0) { throw "git $args failed ($LASTEXITCODE)" }
}

Write-Host '==> updating dev'
Invoke-Git -C $Root fetch origin dev
if (Test-Path (Join-Path $Src '.git')) {
    Invoke-Git -C $Src checkout --force --detach origin/dev
    Invoke-Git -C $Src clean -fd
} else {
    Invoke-Git -C $Root worktree prune
    Invoke-Git -C $Root worktree add --force --detach $Src origin/dev
}
Invoke-Git -C $Src log -1 --format='==> building dev at %h %s'

if (-not $Version) {
    $line = Select-String -Path (Join-Path $Src 'Cargo.toml') -Pattern '^version\s*=\s*"(.*)"' | Select-Object -First 1
    if (-not $line) { throw 'Could not read the version from Cargo.toml' }
    $Version = $line.Matches[0].Groups[1].Value
}

function Find-Iscc {
    if ($IsccPath) {
        if (-not (Test-Path $IsccPath)) { throw "ISCC.exe not found at $IsccPath" }
        return $IsccPath
    }
    $cmd = Get-Command ISCC.exe -ErrorAction SilentlyContinue
    if ($cmd) { return $cmd.Source }
    $candidates = @(
        "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe",
        "$env:ProgramFiles\Inno Setup 6\ISCC.exe",
        "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe"
    )
    foreach ($c in $candidates) { if (Test-Path $c) { return $c } }
    throw 'ISCC.exe not found. Install Inno Setup 6 (winget install JRSoftware.InnoSetup) or pass -IsccPath.'
}

$iscc = Find-Iscc

if (-not $SkipBuild) {
    Write-Host '==> cargo build --release'
    Push-Location $Src
    try {
        cargo build --release --locked --target-dir $Target --features speech
        if ($LASTEXITCODE -ne 0) { throw "cargo build failed ($LASTEXITCODE)" }
        cargo build --release --locked --target-dir $Target -p agentory-helper
        if ($LASTEXITCODE -ne 0) { throw "helper build failed ($LASTEXITCODE)" }
    } finally { Pop-Location }
}

$exe = Join-Path $Target 'release\agentory.exe'
if (-not (Test-Path $exe)) { throw "$exe not found; run without -SkipBuild" }

Write-Host "==> staging $Stage"
if (Test-Path $Stage) { Remove-Item $Stage -Recurse -Force }
New-Item -ItemType Directory -Path $Stage -Force | Out-Null
Copy-Item $exe $Stage
$helper = Join-Path $Target 'release\agentory-helper.exe'
if (-not (Test-Path $helper)) { throw "$helper not found; run without -SkipBuild" }
Copy-Item $helper $Stage
$dlls = Get-ChildItem (Join-Path $Target 'release\*.dll')
if (-not $dlls) { throw "No sherpa-onnx DLLs in $Target\release; voice recognition needs a build with --features speech (run without -SkipBuild)" }
Copy-Item $dlls.FullName $Stage
& (Join-Path $Src 'scripts\fetch-conpty.ps1') -OutputDirectory (Join-Path $Stage 'conpty')
Copy-Item (Join-Path $Src 'packaging\NOTICE.txt') (Join-Path $Stage 'NOTICE.txt')
$license = Join-Path $Src 'LICENSE'
if (Test-Path $license) { Copy-Item $license $Stage }

Write-Host "==> ISCC $Version"
& $iscc "/DAppVersion=$Version" "/O$OutDir" $Iss
if ($LASTEXITCODE -ne 0) { throw "ISCC failed ($LASTEXITCODE)" }

$out = Join-Path $OutDir "Agentory-Setup-$Version.exe"
Write-Host "==> installer: $out"
