# Resolve only published Cargo sources or explicitly matched archives.
# The same policy is used by the online refresh and the offline exporter.
function Get-CampfireNoticeSource($Package) {
    $metadataPath = Join-Path (Split-Path -Parent $Package.manifest_path) '.cargo_vcs_info.json'
    $published = if (Test-Path -LiteralPath $metadataPath) {
        Get-Content -LiteralPath $metadataPath -Raw | ConvertFrom-Json
    }
    # Neither EBML archive records a commit, and the Iced release commit
    # is unavailable. At the pinned revisions the original manifests and
    # every file in src/ match these exact crates.io releases byte for byte.
    if ($Package.source -ceq 'registry+https://github.com/rust-lang/crates.io-index') {
        if ($Package.repository -ceq 'https://github.com/austinleroy/ebml-iterable' -and
            $Package.version -ceq '0.4.0' -and $Package.name -cin 'ebml-iterable-specification','ebml-iterable-specification-derive') {
            return [pscustomobject]@{
                Revision = '80cec7b7bff29a4eafc3c5e1c53024bcc7506d14'
                Directory = $Package.name.Substring('ebml-iterable-'.Length)
                Matched = $true
            }
        }
        if ($Package.repository -ceq 'https://github.com/iced-rs/iced' -and
            $Package.name -ceq 'iced_tiny_skia' -and $Package.version -ceq '0.14.1' -and
            $published.git.sha1 -ceq '0ecf60664df7b8ac7d7aef5f7279d5323027f693') {
            return [pscustomobject]@{
                Revision = '38237dd294da3256c2ac4d3f8288fc73956c91e0'
                Directory = 'tiny_skia'
                Matched = $true
            }
        }
    }
    if ($published) {
        return [pscustomobject]@{
            Revision = $published.git.sha1
            Directory = [string]$published.path_in_vcs
            Matched = $false
        }
    }
}
