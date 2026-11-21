param(
    [switch]$SkipInstall,
    [string]$SigningKeyFile,
    [UInt64]$UpdateSequence
)

$ErrorActionPreference = 'Stop'
if ([bool]$SigningKeyFile -ne ($UpdateSequence -gt 0)) {
    throw 'Pass -SigningKeyFile and a positive -UpdateSequence together'
}
if ($SigningKeyFile) {
    $SigningKeyFile = (Resolve-Path -LiteralPath $SigningKeyFile).Path
}
Push-Location -LiteralPath $PSScriptRoot
$buildLock = $null
try {
    . (Join-Path $PSScriptRoot 'tools/build-verification.ps1')
    $metadataText = @(cargo metadata --locked --no-deps --format-version=1)
    if ($LASTEXITCODE) { throw 'Cannot resolve the Cargo target directory' }
    $metadata = ($metadataText -join "`n") | ConvertFrom-Json
    $buildTarget = [IO.Path]::GetFullPath($metadata.target_directory)
    if ($buildTarget.TrimEnd('\', '/') -eq [IO.Path]::GetPathRoot($buildTarget).TrimEnd('\', '/')) { throw 'A drive root cannot be used as Cargo target' }
    New-Item -ItemType Directory -Path $buildTarget -Force | Out-Null
    $buildLock = [IO.File]::Open((Join-Path $buildTarget 'campfire-test-build.lock'), [IO.FileMode]::OpenOrCreate, [IO.FileAccess]::ReadWrite, [IO.FileShare]::None)
    . (Join-Path $PSScriptRoot 'tools/test-runner-build.ps1')
    $expectedSource = Get-CampfireBuildSource $PSScriptRoot
    if ($SigningKeyFile -and (-not $expectedSource.Revision -or $expectedSource.Modified)) {
        throw 'Sign only builds from a clean Git revision'
    }
    $stampPath = Join-Path $buildTarget 'campfire-release-source.json'
    $stamp = $null
    if (Test-Path -LiteralPath $stampPath) {
        try { $stamp = Get-Content -LiteralPath $stampPath -Raw | ConvertFrom-Json } catch { $stamp = $null }
    }
    $packageStampPath = Join-Path $buildTarget 'campfire-test-source.json'
    $packageStamp = $null
    if (Test-Path -LiteralPath $packageStampPath) {
        try { $packageStamp = Get-Content -LiteralPath $packageStampPath -Raw | ConvertFrom-Json } catch { $packageStamp = $null }
    }
    # Reuse the verified package only for this exact checkout and tracked state.
    # Dependencies survive cleanup when switching worktrees or source revisions.
    $rebuilt = $false
    if ($null -eq $stamp -or $stamp.schema_version -ne 1 -or $stamp.project -ne $PSScriptRoot -or
        -not (Test-CampfireBuildSource $expectedSource $stamp.source) -or
        $null -eq $packageStamp -or $packageStamp.project -ne $PSScriptRoot -or
        $packageStamp.head -cne $expectedSource.Revision -or $packageStamp.profile -cne 'release') {
        Clear-CampfireTestPackage $buildTarget release
        $rebuilt = $true
    }
    while ($true) {
        $buildMessages = @(cargo build --release --locked --target-dir $buildTarget --message-format=json-render-diagnostics)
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
        $applicationMessage = $buildMessages | ForEach-Object { $_ | ConvertFrom-Json } |
            Where-Object { $_.reason -eq 'compiler-artifact' -and $_.executable -eq $applicationArtifacts[0] }
        $buildScript = @($buildMessages | ForEach-Object { $_ | ConvertFrom-Json } |
            Where-Object { $_.reason -eq 'build-script-executed' -and $_.package_id -eq $applicationMessage.package_id })
        if ($buildScript.Count -ne 1) { throw 'Cargo did not report exactly one Campfire build manifest' }
        $currentSource = Get-CampfireBuildSource $PSScriptRoot
        if (-not (Test-CampfireBuildSource $expectedSource $currentSource)) {
            throw 'Source changed during compilation; the executable will not be distributed'
        }
        try {
            $manifest = Get-Content -LiteralPath (Join-Path $buildScript[0].out_dir 'build-manifest.json') -Raw | ConvertFrom-Json
            Assert-CampfireBuildManifest $manifest $expectedSource $currentSource
        } catch {
            if ($rebuilt) { throw }
            # A direct Cargo invocation may have replaced shared build-script
            # output since the verified run. Retry package-clean exactly once.
            Clear-CampfireTestPackage $buildTarget release
            $rebuilt = $true
            continue
        }
        break
    }
    $distribution = Join-Path $PSScriptRoot 'dist'
    New-Item -ItemType Directory -Path $distribution -Force | Out-Null
    Copy-Item -LiteralPath $applicationArtifacts[0] -Destination (Join-Path $distribution 'Campfire.exe') -Force
    $releaseManifest = [ordered]@{
        schema_version = 1
        executable_sha256 = (Get-FileHash -LiteralPath (Join-Path $distribution 'Campfire.exe') -Algorithm SHA256).Hash.ToLowerInvariant()
        executable_bytes = (Get-Item -LiteralPath (Join-Path $distribution 'Campfire.exe')).Length
        build = $manifest
    }
    $manifestPath = Join-Path $distribution 'Campfire.manifest.json'
    [IO.File]::WriteAllText($manifestPath, ($releaseManifest | ConvertTo-Json -Depth 10), [Text.UTF8Encoding]::new($false))
    $stamp = @{schema_version=1;project=$PSScriptRoot;source=$expectedSource}
    [IO.File]::WriteAllText($stampPath, ($stamp | ConvertTo-Json -Depth 4), [Text.UTF8Encoding]::new($false))
    # The stable test runner uses this marker too. It must not trust an older
    # test checkout after a release build replaced the shared package output.
    $packageStamp = @{project=$PSScriptRoot;head=$expectedSource.Revision;profile='release'}
    [IO.File]::WriteAllText($packageStampPath, ($packageStamp | ConvertTo-Json), [Text.UTF8Encoding]::new($false))
    $updateManifest = Join-Path $distribution 'Campfire.update.json'
    if (Test-Path -LiteralPath $updateManifest) {
        Remove-Item -LiteralPath $updateManifest -Force
    }
    if ($SigningKeyFile) {
        $arguments = '--sign-portable-update "{0}" {1} "{2}"' -f $distribution, $UpdateSequence, $SigningKeyFile
        $signer = Start-Process -FilePath (Join-Path $distribution 'Campfire.exe')  -ArgumentList $arguments -WindowStyle Hidden -Wait -PassThru
        if ($signer.ExitCode -ne 0 -or -not (Test-Path -LiteralPath $updateManifest -PathType Leaf)) {
            throw 'Could not sign the portable update'
        }
        Write-Output $updateManifest
    }
    Write-Output (Join-Path $distribution 'Campfire.exe')
    Write-Output $manifestPath
    if (-not $SkipInstall) {
        & (Join-Path $PSScriptRoot 'install.ps1')
    }
} finally {
    if ($buildLock) { $buildLock.Dispose() }
    Pop-Location
}
