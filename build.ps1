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
    $applicationMessage = $buildMessages | ForEach-Object { $_ | ConvertFrom-Json } |
        Where-Object { $_.reason -eq 'compiler-artifact' -and $_.executable -eq $applicationArtifacts[0] }
    $buildScript = @($buildMessages | ForEach-Object { $_ | ConvertFrom-Json } |
        Where-Object { $_.reason -eq 'build-script-executed' -and $_.package_id -eq $applicationMessage.package_id })
    if ($buildScript.Count -ne 1) { throw 'Cargo did not report exactly one Campfire build manifest' }
    $manifest = Get-Content -LiteralPath (Join-Path $buildScript[0].out_dir 'build-manifest.json') -Raw | ConvertFrom-Json
    $releaseManifest = [ordered]@{
        schema_version = 1
        executable_sha256 = (Get-FileHash -LiteralPath (Join-Path $distribution 'Campfire.exe') -Algorithm SHA256).Hash.ToLowerInvariant()
        executable_bytes = (Get-Item -LiteralPath (Join-Path $distribution 'Campfire.exe')).Length
        build = $manifest
    }
    $manifestPath = Join-Path $distribution 'Campfire.manifest.json'
    [IO.File]::WriteAllText($manifestPath, ($releaseManifest | ConvertTo-Json -Depth 10), [Text.UTF8Encoding]::new($false))
    Write-Output (Join-Path $distribution 'Campfire.exe')
    Write-Output $manifestPath
    if (-not $SkipInstall) {
        & (Join-Path $PSScriptRoot 'install.ps1')
    }
} finally {
    Pop-Location
}
