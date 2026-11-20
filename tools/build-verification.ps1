function Get-CampfireBuildSource([string]$ProjectDirectory) {
    $lockHash = (Get-FileHash -LiteralPath (Join-Path $ProjectDirectory 'Cargo.lock') -Algorithm SHA256).Hash.ToLowerInvariant()
    $repository = & git -C $ProjectDirectory rev-parse --show-toplevel 2>$null
    if ($LASTEXITCODE -ne 0 -or [IO.Path]::GetFullPath($repository).TrimEnd('\', '/') -ne [IO.Path]::GetFullPath($ProjectDirectory).TrimEnd('\', '/')) {
        return [pscustomobject]@{Revision=$null;Modified=$null;Changes=$null;LockHash=$lockHash}
    }
    $revision = (& git -C $ProjectDirectory rev-parse HEAD).Trim()
    if ($LASTEXITCODE) { throw 'Cannot read source revision' }
    $changes = @(& git -C $ProjectDirectory diff HEAD --binary --no-ext-diff --no-textconv)
    if ($LASTEXITCODE) { throw 'Cannot inspect tracked source changes' }
    $status = @(& git -C $ProjectDirectory status --porcelain --untracked-files=no)
    if ($LASTEXITCODE) { throw 'Cannot inspect source status' }
    $digest = [Security.Cryptography.SHA256]::Create()
    try {
        $signature = [BitConverter]::ToString($digest.ComputeHash([Text.Encoding]::UTF8.GetBytes(($changes -join "`n")))).Replace('-', '').ToLowerInvariant()
    } finally { $digest.Dispose() }
    [pscustomobject]@{Revision=$revision;Modified=($status.Count -gt 0);Changes=$signature;LockHash=$lockHash}
}

function Test-CampfireBuildSource($Expected, $Current) {
    return ($null -ne $Current -and $Expected.Revision -ceq $Current.Revision -and
        $Expected.Modified -ceq $Current.Modified -and $Expected.Changes -ceq $Current.Changes -and
        $Expected.LockHash -ceq $Current.LockHash)
}

function Assert-CampfireBuildManifest($Manifest, $Expected, $Current) {
    if (-not (Test-CampfireBuildSource $Expected $Current)) {
        throw 'Source changed during compilation; the executable will not be distributed'
    }
    if ($Manifest.schema_version -ne 1 -or $Manifest.application -cne 'Campfire' -or
        $Manifest.profile -cne 'release' -or $Manifest.git_revision -cne $Expected.Revision -or
        $Manifest.modified_checkout -cne $Expected.Modified -or $Manifest.cargo_lock_sha256 -cne $Expected.LockHash) {
        throw 'Build provenance does not match this checkout; the executable will not be distributed'
    }
}
