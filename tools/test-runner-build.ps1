function Clear-CampfireTestPackage([string]$BuildTarget, [string]$BuildProfile, [string]$Package = 'campfire') {
    if (-not (Test-Path -LiteralPath (Join-Path $BuildTarget 'CACHEDIR.TAG'))) {
        # A fresh target may already contain fixture data, but Cargo refuses to
        # clean an unmarked directory. Let the first compilation initialize it.
        foreach ($profile in 'debug', 'release') {
            $fingerprints = Join-Path $BuildTarget "$profile\.fingerprint"
            if ((Test-Path -LiteralPath $fingerprints) -and
                @(Get-ChildItem -LiteralPath $fingerprints -Filter 'campfire-*' -ErrorAction Stop).Count) {
                throw 'Unmarked Cargo target contains old Campfire artifacts; select an initialized Cargo target instead'
            }
        }
        return
    }
    $cleanup = @('clean', '--package', $Package, '--target-dir', $BuildTarget)
    if ($BuildProfile -eq 'release') { $cleanup += '--release' }
    cargo @cleanup
    if ($LASTEXITCODE) { throw 'Package cleanup failed' }
}
