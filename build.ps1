param([switch]$SkipInstall)

$ErrorActionPreference = 'Stop'
Push-Location -LiteralPath $PSScriptRoot
try {
    $buildMessages = @(cargo build --release --locked --message-format=json-render-diagnostics)
    if ($LASTEXITCODE -ne 0) { throw 'Release build failed' }
    $applicationArtifacts = @(
        foreach ($message in $buildMessages) {
            $artifact = $message | ConvertFrom-Json
            if ($artifact.reason -eq 'compiler-artifact' -and
                $artifact.target.name -eq 'campfire' -and
                $artifact.target.kind -contains 'bin' -and
                $artifact.executable) {
                $artifact.executable
            }
        }
    )
    if ($applicationArtifacts.Count -ne 1) {
        throw 'Cargo did not report exactly one Campfire executable'
    }
    $distribution = Join-Path $PSScriptRoot 'dist'
    New-Item -ItemType Directory -Path $distribution -Force | Out-Null
    Copy-Item -LiteralPath $applicationArtifacts[0] -Destination (Join-Path $distribution 'Campfire.exe') -Force
    Write-Output (Join-Path $distribution 'Campfire.exe')
    if (-not $SkipInstall) {
        & (Join-Path $PSScriptRoot 'install.ps1')
    }
} finally {
    Pop-Location
}
