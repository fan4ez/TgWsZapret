[CmdletBinding()]
param([switch]$NoRun, [switch]$Test)
$ErrorActionPreference = 'Stop'
$root = $PSScriptRoot
$manifest = Join-Path $root 'Cargo.toml'
$target = Join-Path $root 'target'
$exe = Join-Path $target 'release\tgwszapret.exe'
$expected = '5.0.0'
if (-not (Test-Path -LiteralPath $manifest)) { throw "Cargo.toml not found: $manifest" }
$versionLine = Select-String -LiteralPath $manifest -Pattern '^version\s*=\s*"([^\"]+)"' | Select-Object -First 1
if (-not $versionLine -or $versionLine.Matches[0].Groups[1].Value -ne $expected) {
    throw "Wrong source version. Expected $expected in $manifest"
}
$running = @(Get-Process -Name 'tgwszapret' -ErrorAction SilentlyContinue)
if ($running.Count -gt 0) {
    Write-Host 'A launcher process is already running. Exit it from the notification area (tray), then run this script again.'
    $running | Select-Object Id, Path | Format-Table -AutoSize
    exit 1
}
Push-Location -LiteralPath $root
try {
    Write-Host "Building TgWsZapret $expected WIP 3 from $manifest"
    if ($Test) {
        & cargo test --manifest-path $manifest --target-dir $target
        if ($LASTEXITCODE -ne 0) { throw 'cargo test failed' }
    }
    & cargo build --release --manifest-path $manifest --target-dir $target
    if ($LASTEXITCODE -ne 0) { throw 'cargo build failed; not starting an old executable' }
    if (-not (Test-Path -LiteralPath $exe -PathType Leaf)) { throw "Build output not found: $exe" }
    $actual = (Get-Item -LiteralPath $exe).VersionInfo.ProductVersion
    if ($actual -ne $expected -and $actual -ne "$expected.0") {
        throw "Unexpected EXE ProductVersion '$actual'; expected $expected. Not launching. File: $exe"
    }
    Write-Host "Built: $exe"
    Write-Host "ProductVersion: $actual"
    if (-not $NoRun) { Start-Process -FilePath $exe -WorkingDirectory $root }
} finally {
    Pop-Location
}
