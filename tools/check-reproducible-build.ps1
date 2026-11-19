param()

$ErrorActionPreference = 'Stop'
$repository = Split-Path -Parent $PSScriptRoot
Push-Location -LiteralPath $repository
try {
    $runs = @(
        foreach ($iteration in 1..2) {
            cargo clean --package campfire --release
            if ($LASTEXITCODE -ne 0) { throw 'Campfire release cleanup failed' }
            & (Join-Path $repository 'build.ps1') -SkipInstall | Write-Host
            $manifest = Get-Content -LiteralPath (Join-Path $repository 'dist/Campfire.manifest.json') -Raw | ConvertFrom-Json
            [ordered]@{
                iteration = $iteration
                executable_sha256 = $manifest.executable_sha256
                executable_bytes = $manifest.executable_bytes
                build = $manifest.build
            }
        }
    )
    $report = [ordered]@{
        schema_version = 1
        scope = 'Two package-clean builds in the same checkout with cached dependencies and unchanged local toolchain; not a cross-machine reproducibility proof'
        identical_executable = $runs[0].executable_sha256 -eq $runs[1].executable_sha256
        identical_manifest = ($runs[0].build | ConvertTo-Json -Depth 10 -Compress) -eq ($runs[1].build | ConvertTo-Json -Depth 10 -Compress)
        runs = $runs
    }
    $directory = Join-Path $repository 'target/provenance'
    New-Item -ItemType Directory -Path $directory -Force | Out-Null
    $path = Join-Path $directory 'reproducibility.json'
    [IO.File]::WriteAllText($path, ($report | ConvertTo-Json -Depth 15), [Text.UTF8Encoding]::new($false))
    Write-Output $path
    if (-not $report.identical_executable -or -not $report.identical_manifest) {
        throw 'Rebuilt artifacts differ; see the local reproducibility report'
    }
} finally {
    Pop-Location
}
