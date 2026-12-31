param([string]$DataDirectory)

$ErrorActionPreference = 'Stop'
$projectRoot = Split-Path -Parent $PSScriptRoot
. (Join-Path $PSScriptRoot 'build-verification.ps1')
if (-not $DataDirectory) {
    $commonGit = (& git -C $projectRoot rev-parse --path-format=absolute --git-common-dir).Trim()
    if ($LASTEXITCODE) { throw 'Cannot locate the common repository directory' }
    $DataDirectory = Join-Path (Split-Path -Parent $commonGit) 'target/ui-fixtures/slot-1/DataCampfire/Profiles/build-guards/DataCampfire/Settings/Diagnostics'
}
$fixtureRoot = Join-Path ([IO.Path]::GetFullPath($DataDirectory)) ([guid]::NewGuid().ToString('N'))
$source = Get-CampfireBuildSource $projectRoot
. (Join-Path $PSScriptRoot 'test-runner-build.ps1')

$freshTarget = Join-Path $fixtureRoot 'fresh-target'
New-Item -ItemType Directory -Path $freshTarget -Force | Out-Null
[IO.File]::WriteAllText((Join-Path $freshTarget 'campfire-test-build.lock'), '')
Clear-CampfireTestPackage $freshTarget release
$cacheTag = Join-Path $freshTarget 'CACHEDIR.TAG'
if ((Get-Content -LiteralPath $cacheTag -TotalCount 1) -cne 'Signature: 8a477f597d28d172789f06886806bc55') {
    throw 'New runner target was not marked as a Cargo cache'
}

$unrelatedTarget = Join-Path $fixtureRoot 'unrelated-target'
New-Item -ItemType Directory -Path $unrelatedTarget -Force | Out-Null
[IO.File]::WriteAllText((Join-Path $unrelatedTarget 'user-file.txt'), 'preserve this file')
$unrelatedRejected = $false
try { Clear-CampfireTestPackage $unrelatedTarget release } catch {
    $unrelatedRejected = $_.Exception.Message -like 'Unmarked Cargo target contains unexpected entries*'
}
if (-not $unrelatedRejected -or (Test-Path -LiteralPath (Join-Path $unrelatedTarget 'CACHEDIR.TAG'))) {
    throw 'An unrelated directory was accepted as a Cargo cache'
}

function Invoke-BuildGuardCase {
    param(
        [string]$Name, [bool]$SameProject, [bool]$ValidManifest,
        [int]$ExpectedBuilds, [int]$ExpectedCleans, [int]$ExpectedCopies,
        [string]$RunnerState = 'same', [string]$PathCase = ''
    )
    $caseRoot = Join-Path $fixtureRoot $Name
    New-Item -ItemType Directory -Path $caseRoot -Force | Out-Null
    [IO.File]::WriteAllText((Join-Path $caseRoot 'CACHEDIR.TAG'), 'mock Cargo target; no native Cargo is executed')
    $stamp = @{schema_version=1;project=$(if ($SameProject) {$projectRoot} else {'different-worktree'});source=$source}
    [IO.File]::WriteAllText((Join-Path $caseRoot 'campfire-release-source.json'), ($stamp | ConvertTo-Json -Depth 4))
    $packageStamp = @{project=$(if ($RunnerState -eq 'other') {'different-test-worktree'} else {$projectRoot});head=$source.Revision;profile='release'}
    $packageJson = if ($RunnerState -eq 'corrupt') {'interrupted cache metadata'} else {$packageStamp | ConvertTo-Json}
    [IO.File]::WriteAllText((Join-Path $caseRoot 'campfire-test-source.json'), $packageJson)
    if ($RunnerState -like 'v2-*') {
        $ownerPath = Join-Path $caseRoot 'campfire-test-source.json'
        $releaseProject = if ($RunnerState -eq 'v2-other-release') { 'different-test-worktree' } else { $projectRoot }
        $releaseRevision = if ($RunnerState -eq 'v2-stale-head') { '0' * 40 } else { $source.Revision }
        Set-CampfireTestPackageOwner $ownerPath $releaseProject $releaseRevision release libtest
        # The last operation is debug. Release must consult its own owner, not
        # either the legacy last-operation fields or the owner of another profile.
        Set-CampfireTestPackageOwner $ownerPath 'different-debug-worktree' $source.Revision debug libtest
    }
    $manifest = @{
        schema_version=1;application='Campfire';profile='release'
        git_revision=$(if ($ValidManifest) {$source.Revision} else {'0' * 40})
        modified_checkout=$source.Modified;cargo_lock_sha256=$source.LockHash
    }
    $bytes = [byte[]]@(1, 2, 3, 4)
    switch ($PathCase) {
        'manifest' { $manifest.extra = $caseRoot }
        'json' { $bytes = [Text.Encoding]::UTF8.GetBytes(($caseRoot | ConvertTo-Json)) }
        'wide' {
            # Start on an odd offset and cross a scanner buffer boundary.
            $bytes = [byte[]]::new(1MB - 3) + [Text.Encoding]::Unicode.GetBytes($caseRoot.Replace('\', '/'))
        }
        'opus' {
            $prefix = [Text.Encoding]::UTF8.GetBytes($caseRoot + '\')
            $bytes = [byte[]]::new(1MB - $prefix.Length) + $prefix + [Text.Encoding]::ASCII.GetBytes('opus\src\fixture.c' + [char]0)
        }
    }
    [IO.File]::WriteAllText((Join-Path $caseRoot 'build-manifest.json'), ($manifest | ConvertTo-Json))
    [IO.File]::WriteAllBytes((Join-Path $caseRoot 'not-executed.bin'), $bytes)
    $caseState = [pscustomobject]@{Builds=0;Cleans=0;Copies=0}
    function cargo {
        param([Parameter(ValueFromRemainingArguments=$true)][string[]]$Arguments)
        $global:LASTEXITCODE = 0
        switch ($Arguments[0]) {
            'metadata' { @{target_directory=$caseRoot} | ConvertTo-Json -Compress }
            'clean' { $caseState.Cleans++ }
            'build' {
                $caseState.Builds++
                $flags = $env:CARGO_ENCODED_RUSTFLAGS.Split([char]31)
                if ($flags -cnotcontains "--remap-path-prefix=$caseRoot=/target") { throw 'Target path was not remapped' }
                @{reason='compiler-artifact';package_id='mock-campfire';target=@{name='campfire';kind=@('bin')};executable=(Join-Path $caseRoot 'not-executed.bin')} | ConvertTo-Json -Depth 4 -Compress
                @{reason='build-script-executed';package_id='mock-campfire';out_dir=$caseRoot} | ConvertTo-Json -Compress
            }
            default { throw 'Unexpected native Cargo operation in a mock test' }
        }
    }
    function Copy-Item {
        param([string]$LiteralPath, [string]$Destination, [switch]$Force)
        $caseState.Copies++
        # Stop at the publication boundary. No EXE or existing dist file is changed.
        throw 'BUILD_GUARD_COPY_BOUNDARY'
    }
    $failure = $null
    try { & (Join-Path $projectRoot 'build.ps1') -SkipInstall | Out-Null } catch { $failure = $_.Exception.Message }
    if ($caseState.Builds -ne $ExpectedBuilds -or $caseState.Cleans -ne $ExpectedCleans -or $caseState.Copies -ne $ExpectedCopies) {
        throw "$Name had unexpected Cargo/copy operations: $($caseState | ConvertTo-Json -Compress)"
    }
    if ($PathCase -eq 'opus') {
        if ($failure -notlike 'The native Opus library*') { throw "Opus retry was not bounded: $failure" }
    } elseif ($PathCase) {
        if ($failure -notlike 'Campfire contains an absolute build path*') { throw "Path guard failed for $Name" }
    } elseif ($ValidManifest) {
        if ($failure -cne 'BUILD_GUARD_COPY_BOUNDARY') { throw "$Name did not reach the verified publication boundary: $failure" }
    } elseif ($failure -notlike 'Build provenance does not match*') {
        throw "$Name did not reject stale provenance: $failure"
    }
    [pscustomobject]@{Case=$Name;Builds=$caseState.Builds;Cleans=$caseState.Cleans;Copies=$caseState.Copies;Passed=$true}
}

Invoke-BuildGuardCase 'unchanged-verified-source' $true $true 1 0 1
Invoke-BuildGuardCase 'stale-cache-retries-once' $true $false 2 1 0
Invoke-BuildGuardCase 'changed-worktree-cleans-first' $false $false 1 1 0
Invoke-BuildGuardCase 'runner-switched-the-package' $true $true 1 1 1 'other'
Invoke-BuildGuardCase 'interrupted-source-marker' $true $true 1 1 1 'corrupt'
Invoke-BuildGuardCase 'v2-debug-does-not-invalidate-current-release' $true $true 1 0 1 'v2-other-debug'
Invoke-BuildGuardCase 'v2-release-owner-still-requires-cleanup' $true $true 1 1 1 'v2-other-release'
Invoke-BuildGuardCase 'v2-release-keeps-strict-revision-check' $true $true 1 1 1 'v2-stale-head'
Invoke-BuildGuardCase 'json-escaped-executable-path' $true $true 1 0 0 -PathCase json
Invoke-BuildGuardCase 'unaligned-wide-path' $true $true 1 0 0 -PathCase wide
Invoke-BuildGuardCase 'json-escaped-manifest-path' $true $true 1 0 0 -PathCase manifest
Invoke-BuildGuardCase 'native-diagnostics-retry' $true $true 2 1 0 -PathCase opus

$changed = [pscustomobject]@{Revision=$source.Revision;Modified=$source.Modified;Changes='changed';LockHash=$source.LockHash}
$rejected = $false
try { Assert-CampfireBuildManifest @{} $source $changed } catch {
    $rejected = $_.Exception.Message -like 'Source changed during compilation*'
}
if (-not $rejected) { throw 'Concurrent tracked-source changes were accepted' }
'Concurrent source-change rejection passed'
