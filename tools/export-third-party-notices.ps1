param()

$ErrorActionPreference = 'Stop'
$repository = Split-Path -Parent $PSScriptRoot
function Export-ThirdPartyNotices([string]$Target, [string]$PlatformName, [string]$CatalogName) {
    $metadataText = (cargo metadata --locked --offline --format-version 1 --filter-platform $Target) -join "`n"
    if ($LASTEXITCODE -ne 0) { throw 'Locked offline dependency metadata unavailable; run cargo fetch --locked first' }
    $metadata = $metadataText | ConvertFrom-Json
    $resolved = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    foreach ($node in $metadata.resolve.nodes) { [void]$resolved.Add($node.id) }
    $workspacePackages = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    foreach ($member in $metadata.workspace_members) { [void]$workspacePackages.Add($member) }
    $texts = @{}
    $upstream = if (Test-Path -LiteralPath assets/licenses/upstream.json) { Get-Content -LiteralPath assets/licenses/upstream.json -Raw | ConvertFrom-Json } else { $null }
    if ($upstream) {
        foreach ($document in $upstream.texts) {
            $digest = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData([Text.Encoding]::UTF8.GetBytes($document.text))).ToLowerInvariant()
            if ($digest -ne $document.sha256) { throw 'Supplemental notice checksum mismatch' }
            $texts[$digest] = $document.text
        }
    }
    $references = if (Test-Path -LiteralPath assets/licenses/reference.json) { Get-Content -LiteralPath assets/licenses/reference.json -Raw | ConvertFrom-Json } else { $null }
    # Exact paths/versions make inclusion deliberate, including native wrappers
    # which are workspace members but contain third-party sources and models.
    $localPackages = @{
        'noq-udp' = @{ version='1.4.1'; path='vendor/noq-udp' }
        'igd-next' = @{ version='0.18.0'; path='vendor/igd-next' }
        'moq-video' = @{ version='0.1.23'; path='vendor/moq-video' }
        'sonora' = @{ version='0.3.0'; path='vendor/sonora' }
        'sonora-ns' = @{ version='0.3.0'; path='vendor/sonora-ns' }
        'campfire-rnnoise' = @{ version='0.1.0'; path='vendor/campfire-rnnoise' }
        'campfire-deepfilter' = @{ version='0.1.0'; path='vendor/campfire-deepfilter' }
        'campfire-libdf-runtime' = @{ version='0.5.7-pre'; path='vendor/campfire-deepfilter/runtime' }
    }
    $missing = @()
    $packages = @(
        foreach ($package in ($metadata.packages | Sort-Object name,version)) {
            if (-not $resolved.Contains($package.id)) { continue }
            $root = [IO.Path]::GetFullPath((Split-Path -Parent $package.manifest_path)).TrimEnd('\','/')
            $policy = $localPackages[$package.name]
            $isLocalPatch = $policy -and -not $package.source -and $policy.version -ceq $package.version -and
                $root.Equals([IO.Path]::GetFullPath((Join-Path $repository $policy.path)), [StringComparison]::OrdinalIgnoreCase)
            if ($workspacePackages.Contains($package.id) -and -not $isLocalPatch) { continue }
            if (-not $isLocalPatch -and (-not $package.source -or -not $package.source.StartsWith('registry+'))) {
                throw "Non-registry dependency requires an explicit notices policy: $($package.name)"
            }
            $prefix = $root + [IO.Path]::DirectorySeparatorChar
            $files = @(
                Get-ChildItem -LiteralPath $root -Recurse -File -Force | Where-Object {
                    $_.Name -match '(?i)(^|[._-])(licen[cs]e|copying|notice|copyright|unlicense|ofl|ufl)([._-]|$)' -and
                    $_.Extension -notin @('.rs','.c','.h','.cpp','.cc','.py','.sh','.js','.ts','.ttf','.woff','.png','.json','.toml') -and
                    -not ($_.Attributes -band [IO.FileAttributes]::ReparsePoint)
                }
                if ($package.license_file) {
                    $declaredPath = if ([IO.Path]::IsPathRooted($package.license_file)) { $package.license_file } else { Join-Path $root $package.license_file }
                    Get-Item -LiteralPath $declaredPath
                }
            ) | Sort-Object FullName -Unique
            $notices = @(
                foreach ($file in $files) {
                    $fullPath = [IO.Path]::GetFullPath($file.FullName)
                    if ($file.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw "Reparse-point license file: $($package.name)" }
                    if (-not $fullPath.StartsWith($prefix, [StringComparison]::OrdinalIgnoreCase)) {
                        throw "License file outside package root: $($package.name)"
                    }
                    if ($file.Length -gt 1MB) { throw "License file exceeds 1 MiB: $($package.name)" }
                    $text = [Text.UTF8Encoding]::new($false,$true).GetString([IO.File]::ReadAllBytes($fullPath)).Replace("`r`n","`n")
                    $bytes = [Text.Encoding]::UTF8.GetBytes($text)
                    $digest = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($bytes)).ToLowerInvariant()
                    $texts[$digest] = $text
                    [ordered]@{ path = [IO.Path]::GetRelativePath($root,$fullPath).Replace('\','/'); sha256 = $digest; kind = 'packaged' }
                }
            )
            $extra = @($upstream.packages | Where-Object { $_.name -eq $package.name -and $_.version -eq $package.version })
            if ($extra.Count) {
                $sourceRevisionInfo = Get-Content -LiteralPath (Join-Path $root '.cargo_vcs_info.json') -Raw | ConvertFrom-Json
                if ($extra.Count -ne 1 -or $extra[0].revision -ne $sourceRevisionInfo.git.sha1) { throw 'Supplemental notice revision mismatch' }
                foreach ($file in $extra[0].files) {
                    if (-not $texts.ContainsKey($file.sha256) -or $file.origin_url -notmatch '^https://raw\.githubusercontent\.com/[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+/[0-9a-f]{40}/') { throw 'Invalid upstream notice reference' }
                    $notices += [ordered]@{ path=$file.path;sha256=$file.sha256;kind='upstream';origin_url=$file.origin_url }
                }
            }
            if ($notices.Count -eq 0) { $missing += "$($package.name) $($package.version): $($package.license)" }
            $referenceIds = @($references.documents | Where-Object { $_.identifier -in @([regex]::Matches([string]$package.license,'[A-Za-z0-9][A-Za-z0-9.+-]*') | ForEach-Object Value) } | ForEach-Object identifier)
            if (-not $notices.Count -and -not $referenceIds.Count) { throw "No notice or reference license text for $($package.name)" }
            $entry = [ordered]@{
                name = $package.name
                version = $package.version
                license_expression = $package.license
                declared_authors = @($package.authors)
                notices = @($notices)
                reference_license_ids = $referenceIds
            }
            if ($package.name -ceq 'moq-vaapi') {
                # The combined package has separate notices for the codec and libva.
                # Reference the complete authors list from this exact published manifest.
                foreach ($required in 'LICENSE','LICENSE.cros-codecs','LICENSE.libva') {
                    if ($required -cnotin $notices.path) { throw "Missing moq-vaapi notice: $required" }
                }
                $entry.declared_authors = @()
                $entry['authors_url'] = "https://docs.rs/crate/moq-vaapi/$($package.version)/source/Cargo.toml.orig"
            }
            $entry
        }
    )
    $catalog = [ordered]@{
        schema_version = 1
        target = $Target
        cargo_lock_sha256 = (Get-FileHash -LiteralPath Cargo.lock -Algorithm SHA256).Hash.ToLowerInvariant()
        scope = "Resolved $PlatformName default-feature dependencies including build and dev tools; packaged notices for registry packages and explicitly pinned local vendors, including embedded model notices"
        packages = $packages
        texts = @($texts.Keys | Sort-Object | ForEach-Object { [ordered]@{sha256=$_;text=$texts[$_]} })
        reference_licenses = @($references.documents)
        missing_notice_files = $missing
    }
    $directory = Join-Path $repository 'assets/licenses'
    New-Item -ItemType Directory -Path $directory -Force | Out-Null
    $path = Join-Path $directory $CatalogName
    $json = $catalog | ConvertTo-Json -Depth 12
    if ([Text.Encoding]::UTF8.GetByteCount($json) -gt 32MB) { throw 'Notices catalog exceeds 32 MiB' }
    [IO.File]::WriteAllText($path, $json.Replace("`r`n","`n") + "`n", [Text.UTF8Encoding]::new($false))
    [pscustomobject]@{Packages=$packages.Count;UniqueTexts=$texts.Count;Missing=$missing.Count;Output=$path}
    if ($missing.Count) { $missing | Write-Output }
}

Push-Location -LiteralPath $repository
try {
    Export-ThirdPartyNotices 'x86_64-pc-windows-msvc' 'Windows' 'third-party.json'
    Export-ThirdPartyNotices 'x86_64-unknown-linux-gnu' 'Linux' 'third-party-linux.json'
} finally {
    Pop-Location
}
