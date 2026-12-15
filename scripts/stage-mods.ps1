param(
    [switch]$SkipBuild,
    [string]$TargetModsDir = ""
)

$ErrorActionPreference = "Stop"
$RepoRoot = Split-Path -Parent $PSScriptRoot
Push-Location $RepoRoot
try {
    if (-not $SkipBuild) {
        if (Get-Command link.exe -ErrorAction SilentlyContinue) {
            cargo build --offline --release --workspace
            if ($LASTEXITCODE -ne 0) {
                throw "cargo build --offline --release --workspace failed ($LASTEXITCODE)"
            }
        }
        else {
            $vcvars = @(
                "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat",
                "C:\Program Files (x86)\Microsoft Visual Studio\18\BuildTools\VC\Auxiliary\Build\vcvars64.bat"
            ) | Where-Object { Test-Path $_ } | Select-Object -First 1
            if (-not $vcvars) {
                throw "link.exe not on PATH and vcvars64.bat not found."
            }
            cmd /c "`"$vcvars`" >nul && cargo build --offline --release --workspace"
            if ($LASTEXITCODE -ne 0) {
                throw "cargo build --offline --release --workspace failed ($LASTEXITCODE)"
            }
        }
    }

    $Dest = if ($TargetModsDir) { $TargetModsDir } else { Join-Path $RepoRoot "dist\mods" }
    $ModDataDir = Join-Path $Dest "six_mods"
    $OverridesDest = Join-Path $ModDataDir "catalog\overrides"
    $PropsDest = Join-Path $ModDataDir "catalog\properties"
    $RobDest = Join-Path $ModDataDir "catalog\robberies"
    $CoopDest = Join-Path $ModDataDir "catalog\coop"
    $GeneratedDest = Join-Path $ModDataDir "catalog\generated"
    $SavesDest = Join-Path $ModDataDir "saves"
    $LogsDest = Join-Path $ModDataDir "logs"

    New-Item -ItemType Directory -Force -Path $Dest, $OverridesDest, $PropsDest, $RobDest, $CoopDest, $GeneratedDest, $SavesDest, $LogsDest | Out-Null

    $ReleaseDir = Join-Path $RepoRoot "target\release"
    if (Test-Path (Join-Path $ReleaseDir "six_core.dll")) {
        Copy-Item (Join-Path $ReleaseDir "six_core.dll") (Join-Path $Dest "six_core.dll") -Force
    }
    foreach ($asi in @("six_interiors", "six_properties", "six_robberies", "six_activities", "six_coop")) {
        $dll = Join-Path $ReleaseDir "$asi.dll"
        if (Test-Path $dll) {
            Copy-Item $dll (Join-Path $Dest "$asi.asi") -Force
        }
    }
    $coopSrv = Join-Path $ReleaseDir "six_coop_server.exe"
    if (Test-Path $coopSrv) {
        Copy-Item $coopSrv (Join-Path $Dest "six_coop_server.exe") -Force
    }

    foreach ($pair in @(
        @("catalog\overrides", $OverridesDest),
        @("catalog\properties", $PropsDest),
        @("catalog\robberies", $RobDest),
        @("catalog\coop", $CoopDest),
        @("catalog\generated", $GeneratedDest)
    )) {
        $srcDir = Join-Path $RepoRoot $pair[0]
        if (Test-Path $srcDir) {
            Get-ChildItem -Path $srcDir -Filter "*.json" -File | ForEach-Object {
                Copy-Item $_.FullName $pair[1] -Force
            }
        }
    }

    Write-Host "Staged six-mods binaries and catalogs into $Dest"
}
finally {
    Pop-Location
}
