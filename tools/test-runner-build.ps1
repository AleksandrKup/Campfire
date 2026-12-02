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
