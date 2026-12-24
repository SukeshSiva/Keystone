$ErrorActionPreference = 'Stop'
$scriptDir = Split-Path -Parent $MyInvocation.MyCommand.Path
Push-Location $scriptDir
try {
    cargo build --release
    if ($LASTEXITCODE -ne 0) { throw "cargo build failed with exit code $LASTEXITCODE" }
    $exe = Join-Path $scriptDir 'target\release\keystone-rs.exe'
    if (-not (Test-Path $exe)) { throw "Release binary not found at $exe" }
    $sizeMB = [Math]::Round((Get-Item $exe).Length / 1MB, 2)
    Write-Host "Built $exe ($sizeMB MB)"
} finally {
    Pop-Location
}
