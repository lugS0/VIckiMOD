# Run only for a play session intended to fill missing stock resources.
[CmdletBinding(SupportsShouldProcess)]
param(
    [string]$Runtime = (Join-Path $PSScriptRoot '..\..\vodka-runtime'),
    [ValidateRange(1, 262144)]
    [int]$ZlibLimitMiB = 16384
)
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path -LiteralPath $Runtime).Path
$launcher = Join-Path $root 'vodka-launcher.exe'
if (-not (Test-Path -LiteralPath $launcher -PathType Leaf)) { throw "Missing launcher at $launcher" }
if (Get-Process -Name 'vodka-launcher', 'vodka' -ErrorAction SilentlyContinue) {
    throw 'Exit VODKA and its launcher before starting a collection session.'
}
# Child process only. No registry changes, no cache purge, no game file writes.
$start = [System.Diagnostics.ProcessStartInfo]::new()
$start.FileName = $launcher
$start.WorkingDirectory = $root
$start.UseShellExecute = $false
$start.EnvironmentVariables['LARP_DSTORAGE_SMALL_ZLIB'] = '1'
$start.EnvironmentVariables['LARP_DSTORAGE_ZLIB_CAP_MB'] = [string]$ZlibLimitMiB
$catalog = Join-Path $root 'mods\six_mods\vehicle-assets\catalog.json'
if (Test-Path -LiteralPath $catalog -PathType Leaf) {
    $entries = (Get-Content -LiteralPath $catalog -Raw | ConvertFrom-Json).assets
    $filters = @($entries | Where-Object system | ForEach-Object {
        "$($_.system)/$($_.source_len - $_.system)"
    } | Sort-Object -Unique)
    if ($filters.Count -gt 0) {
        $start.EnvironmentVariables['VODKA_STREAM_TRACE'] = $filters -join ','
    }
}
if ($PSCmdlet.ShouldProcess($launcher, "Start a collection session with $ZlibLimitMiB MiB zlib cache limit")) {
    $process = [System.Diagnostics.Process]::Start($start)
    $process.Dispose()
    Write-Output 'After play, exit the game and rebuild the catalog with six-logos --assets.'
}
