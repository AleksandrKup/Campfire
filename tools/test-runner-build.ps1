function Get-CampfireTestPackageOwner($Stamp, [ValidateSet('debug', 'release')][string]$BuildProfile) {
    # Accept both ConvertFrom-Json objects and the hashtables used by command models.
    if ($null -eq $Stamp -or ($Stamp -isnot [Collections.IDictionary] -and $Stamp -isnot [pscustomobject])) { return $null }
    $readField = {
        param($Object, [string]$Name)
        if ($Object -is [Collections.IDictionary]) { return $Object[$Name] }
        if ($null -ne $Object) {
            $property = $Object.PSObject.Properties[$Name]
            if ($null -ne $property) { return $property.Value }
        }
        return $null
    }
    $hasSchema = if ($Stamp -is [Collections.IDictionary]) { $Stamp.Contains('schema_version') } else { $null -ne $Stamp.PSObject.Properties['schema_version'] }
    $schema = if ($hasSchema) { $Stamp.schema_version } else { $null }
    if ($hasSchema -and ($schema -isnot [int] -and $schema -isnot [long])) { return $null }
    if ($hasSchema -and $schema -notin @(1, 2)) { return $null }

    $legacy = -not $hasSchema -or $schema -eq 1
    if ($legacy) {
        if ((& $readField $Stamp 'profile') -cne $BuildProfile) { return $null }
        $owner = $Stamp
    } else {
        $owners = & $readField $Stamp 'owners'
        if ($null -eq $owners -or ($owners -isnot [Collections.IDictionary] -and $owners -isnot [pscustomobject])) { return $null }
        $owner = & $readField $owners $BuildProfile
    }
    if ($null -eq $owner -or ($owner -isnot [Collections.IDictionary] -and $owner -isnot [pscustomobject])) { return $null }
    $project = & $readField $owner 'project'
    $revision = & $readField $owner 'head'
    if ($project -isnot [string] -or [string]::IsNullOrWhiteSpace($project) -or
        $revision -isnot [string] -or $revision -cnotmatch '^[0-9a-f]{40}$') { return $null }
    $kind = & $readField $owner 'kind'
    if ($legacy -and $null -eq $kind) {
        # Older release builds wrote no kind; older debug markers were libtests.
        $kind = if ($BuildProfile -ceq 'release') { 'release-bin' } else { 'libtest' }
    }
    if ($kind -isnot [string] -or $kind -cnotin @('libtest', 'iced-fixture', 'release-bin')) { return $null }
    [pscustomobject]@{project=$project;head=$revision;kind=$kind}
}

function Set-CampfireTestPackageOwner(
    [string]$StampPath,
    [ValidateNotNullOrEmpty()][string]$ProjectDirectory,
    [AllowNull()][AllowEmptyString()][string]$Head,
    [ValidateSet('debug', 'release')][string]$BuildProfile,
    [ValidateSet('libtest', 'iced-fixture', 'release-bin')][string]$Kind
) {
    # Unsigned source-archive builds can have no Git revision. Preserve that
    # fact, but Get never treats the resulting owner as a verified cache hit.
    if ($Head -and $Head -cnotmatch '^[0-9a-f]{40}$') { throw 'Invalid source revision for package ownership' }
    $revision = if ([string]::IsNullOrEmpty($Head)) { $null } else { $Head }
    $previous = $null
    if (Test-Path -LiteralPath $StampPath) {
        try { $previous = Get-Content -LiteralPath $StampPath -Raw | ConvertFrom-Json } catch { $previous = $null }
    }
    $owners = [ordered]@{}
    foreach ($profile in @('debug', 'release')) {
        if ($profile -ceq $BuildProfile) {
            $owners[$profile] = [ordered]@{project=$ProjectDirectory;head=$revision;kind=$Kind}
        } elseif ($null -ne ($owner = Get-CampfireTestPackageOwner $previous $profile)) {
            $owners[$profile] = $owner
        }
    }
    # Keep the last-operation fields for old worktrees that do not know v2.
    # Ownership itself is per profile: replacing debug must not bless release.
    $stamp = [ordered]@{
        schema_version=2
        owners=$owners
        project=$ProjectDirectory
        head=$revision
        profile=$BuildProfile
        kind=$Kind
    }
    $temporary = "$StampPath.$([guid]::NewGuid().ToString('N')).tmp"
    try {
        [IO.File]::WriteAllText($temporary, ($stamp | ConvertTo-Json -Depth 5), [Text.UTF8Encoding]::new($false))
        [IO.File]::Move($temporary, $StampPath, $true)
    } finally {
        if (Test-Path -LiteralPath $temporary) { Remove-Item -LiteralPath $temporary -Force }
    }
}

function Clear-CampfireTestPackage([string]$BuildTarget, [string]$BuildProfile, [string]$Package = 'campfire') {
    $cacheTag = Join-Path $BuildTarget 'CACHEDIR.TAG'
    if (-not (Test-Path -LiteralPath $cacheTag)) {
        # The runner creates the target to take its build lock before invoking
        # Cargo. Cargo may leave an existing target unmarked.
        foreach ($profile in 'debug', 'release') {
            $fingerprints = Join-Path $BuildTarget "$profile\.fingerprint"
            if ((Test-Path -LiteralPath $fingerprints) -and
                @(Get-ChildItem -LiteralPath $fingerprints -Filter 'campfire-*' -ErrorAction Stop).Count) {
                throw 'Unmarked Cargo target contains old Campfire artifacts; select an initialized Cargo target instead'
            }
        }
        $runnerEntries = @('.rustc_info.json', 'campfire-test-build.lock', 'ui-fixtures')
        $otherEntries = @(Get-ChildItem -LiteralPath $BuildTarget -Force |
            Where-Object { $_.Name -notin $runnerEntries })
        if ($otherEntries.Count) { throw 'Unmarked Cargo target contains unexpected entries; select an initialized Cargo target instead' }
        [IO.File]::WriteAllText($cacheTag, "Signature: 8a477f597d28d172789f06886806bc55`n# Campfire Cargo build cache.`n")
        return
    }
    $cleanup = @('clean', '--package', $Package, '--target-dir', $BuildTarget)
    if ($BuildProfile -eq 'release') { $cleanup += '--release' }
    else { $cleanup += @('--profile', 'dev') }
    cargo @cleanup
    if ($LASTEXITCODE) { throw 'Package cleanup failed' }
}
