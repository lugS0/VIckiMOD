param(
    [switch]$SkipBuild,
    [string]$TargetModsDir = ""
)

$ErrorActionPreference = "Stop"
$RepoRoot = Split-Path -Parent $PSScriptRoot
Push-Location $RepoRoot
try {
    if (-not $SkipBuild) {
        cargo build --offline --release --workspace
        if ($LASTEXITCODE -ne 0) {
            throw "cargo build --offline --release --workspace failed ($LASTEXITCODE)"
        }
    }

    $Dest = if ($TargetModsDir) { $TargetModsDir } else { Join-Path $RepoRoot "dist\mods" }
    $ModDataDir = Join-Path $Dest "six_mods"
    $OverridesDest = Join-Path $ModDataDir "catalog\overrides"
    $GeneratedDest = Join-Path $ModDataDir "catalog\generated"
    $SavesDest = Join-Path $ModDataDir "saves"
    $LogsDest = Join-Path $ModDataDir "logs"

    New-Item -ItemType Directory -Force -Path $Dest, $OverridesDest, $GeneratedDest, $SavesDest, $LogsDest | Out-Null

    $ReleaseDir = Join-Path $RepoRoot "target\release"
    Copy-Item (Join-Path $ReleaseDir "six_core.dll") (Join-Path $Dest "six_core.dll") -Force
    Copy-Item (Join-Path $ReleaseDir "six_interiors.dll") (Join-Path $Dest "six_interiors.asi") -Force
    Copy-Item (Join-Path $RepoRoot "catalog\overrides\*.json") $OverridesDest -Force

    Write-Host "Staged six_core.dll, six_interiors.asi, and catalog overrides into $Dest"
}
finally {
    Pop-Location
}
