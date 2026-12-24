param(
    [switch]$SkipBuild,
    [string]$TargetModsDir = "",
    [string[]]$Plugins = @("vickimod_interiors", "vickimod_properties"),
    [switch]$AllPlugins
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
    $ModDataDir = Join-Path $Dest "vickimod"
    $OverridesDest = Join-Path $ModDataDir "catalog\overrides"
    $PropsDest = Join-Path $ModDataDir "catalog\properties"
    $RobDest = Join-Path $ModDataDir "catalog\robberies"
    $CoopDest = Join-Path $ModDataDir "catalog\coop"
    $GeneratedDest = Join-Path $ModDataDir "catalog\generated"
    $SavesDest = Join-Path $ModDataDir "saves"
    $LogsDest = Join-Path $ModDataDir "logs"

    $ReleaseDir = Join-Path $RepoRoot "target\release"
    $AllAsi = @("vickimod_interiors", "vickimod_properties", "vickimod_robberies", "vickimod_activities", "vickimod_coop",
                "vickimod_gps", "vickimod_districts", "vickimod_story", "vickimod_vehicles")
    $Selected = if ($AllPlugins) { $AllAsi } else { $Plugins }
    # Verify every selected binary before touching the installation.
    $Required = @("vickimod_core.dll")
    foreach ($plugin in $Selected) {
        if ($plugin -notin $AllAsi) { throw "Unknown player plugin: $plugin" }
        $Required += "$plugin.dll"
    }
    if ($Selected -contains "vickimod_coop") { $Required += "vickimod_coop_server.exe" }
    foreach ($file in $Required) {
        $source = Join-Path $ReleaseDir $file
        if (-not (Test-Path -LiteralPath $source -PathType Leaf)) { throw "Missing player binary: $file" }
        if ([Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes($source)).Contains("vickimod_core_validation_build_v1`0")) {
            throw "Validation build of VIckiMOD Core cannot be staged for players."
        }
    }
    New-Item -ItemType Directory -Force -Path $Dest, $OverridesDest, $PropsDest, $RobDest, $CoopDest, $GeneratedDest, $SavesDest, $LogsDest | Out-Null
    Copy-Item (Join-Path $ReleaseDir "vickimod_core.dll") (Join-Path $Dest "vickimod_core.dll") -Force
    $Features = @("gps", "districts", "story", "vehicles") | Where-Object { $Selected -contains "vickimod_$_" }
    if ($Features) {
        Copy-Item -LiteralPath "docs\feature-notices.txt" -Destination $ModDataDir -Force
        foreach ($feature in $Features) {
            Copy-Item -LiteralPath "config\examples\$feature.json" -Destination (Join-Path $ModDataDir "$feature.example.json") -Force
        }
    }
    foreach ($asi in $AllAsi) {
        $targetAsi = Join-Path $Dest "$asi.asi"
        if ($Selected -contains $asi) {
            $dll = Join-Path $ReleaseDir "$asi.dll"
            Copy-Item $dll $targetAsi -Force
        }
        elseif (Test-Path $targetAsi) {
            Remove-Item $targetAsi -Force
        }
    }

    $coopSrvDest = Join-Path $Dest "vickimod_coop_server.exe"
    if ($AllPlugins -or ($Selected -contains "vickimod_coop")) {
        $coopSrv = Join-Path $ReleaseDir "vickimod_coop_server.exe"
        Copy-Item $coopSrv $coopSrvDest -Force
    }
    elseif (Test-Path $coopSrvDest) {
        Remove-Item $coopSrvDest -Force
    }

    $MapAreas = Join-Path $RepoRoot "catalog\map_areas.json"
    if (Test-Path -LiteralPath $MapAreas -PathType Leaf) {
        Copy-Item -LiteralPath $MapAreas -Destination (Join-Path $ModDataDir "catalog\map_areas.json") -Force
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

    Write-Host "Staged vickimod_core.dll + [$($Selected -join ', ')] into $Dest"
}
finally {
    Pop-Location
}
