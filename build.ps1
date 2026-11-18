param([switch]$SkipInstall)

$ErrorActionPreference = 'Stop'
Push-Location -LiteralPath $PSScriptRoot
try {
    cargo build --release --locked
    if ($LASTEXITCODE -ne 0) { throw 'Release build failed' }
    $distribution = Join-Path $PSScriptRoot 'dist'
    New-Item -ItemType Directory -Path $distribution -Force | Out-Null
    Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'target/release/campfire.exe') -Destination (Join-Path $distribution 'Campfire.exe') -Force
    Write-Output (Join-Path $distribution 'Campfire.exe')
    if (-not $SkipInstall) {
        & (Join-Path $PSScriptRoot 'install.ps1')
    }
} finally {
    Pop-Location
}
