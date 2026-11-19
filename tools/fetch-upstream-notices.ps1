param([switch]$UseGitHubCredentials)

$ErrorActionPreference = 'Stop'
$repository = Split-Path -Parent $PSScriptRoot
Push-Location -LiteralPath $repository
$client = [Net.Http.HttpClient]::new()
$client.Timeout = [TimeSpan]::FromSeconds(30)
$client.MaxResponseContentBufferSize = 8MB
$client.DefaultRequestHeaders.UserAgent.ParseAdd('Campfire-license-inventory/1')
$apiClient = [Net.Http.HttpClient]::new()
$apiClient.Timeout = [TimeSpan]::FromSeconds(30)
$apiClient.MaxResponseContentBufferSize = 8MB
$apiClient.DefaultRequestHeaders.UserAgent.ParseAdd('Campfire-license-inventory/1')
try {
    if ($UseGitHubCredentials) {
        $credentialLines = "protocol=https`nhost=github.com`n`n" | git -c credential.interactive=never credential fill
        if ($LASTEXITCODE -ne 0) { throw 'GitHub credentials unavailable' }
        foreach ($line in $credentialLines) {
            $pair = $line -split '=',2
            if ($pair.Count -eq 2 -and $pair[0] -eq 'password') {
                $apiClient.DefaultRequestHeaders.Authorization = [Net.Http.Headers.AuthenticationHeaderValue]::new('Bearer',$pair[1])
            }
        }
        $credentialLines = $null
        $pair = $null
        $line = $null
    }
    $metadata = ((cargo metadata --locked --offline --format-version 1 --filter-platform x86_64-pc-windows-msvc) -join "`n") | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0) { throw 'Offline Cargo metadata failed' }
    $catalog = Get-Content -LiteralPath assets/licenses/third-party.json -Raw | ConvertFrom-Json
    $trees = @{}
    $texts = @{}
    $failures = @()
    $packages = @(
        foreach ($entry in $catalog.packages) {
            if (@($entry.notices | Where-Object { $_.path -notmatch '/' }).Count) { continue }
            $package = $metadata.packages | Where-Object { $_.name -eq $entry.name -and $_.version -eq $entry.version }
            $vcsPath = Join-Path (Split-Path -Parent $package.manifest_path) '.cargo_vcs_info.json'
            if (-not (Test-Path -LiteralPath $vcsPath)) { $failures += "$($entry.name): no packaged VCS revision"; continue }
            $vcs = Get-Content -LiteralPath $vcsPath -Raw | ConvertFrom-Json
            if ($vcs.git.sha1 -notmatch '^[0-9a-f]{40}$' -or $package.repository -notmatch '^https://github\.com/([A-Za-z0-9_.-]+)/([A-Za-z0-9_.-]+)') {
                $failures += "$($entry.name): unsupported upstream identity"; continue
            }
            $upstream = "$($Matches[1])/$($Matches[2] -replace '\.git$','')"
            $revision = $vcs.git.sha1
            $key = "$upstream/$revision"
            if (-not $trees.ContainsKey($key)) {
                try {
                    $tree = $apiClient.GetStringAsync("https://api.github.com/repos/$upstream/git/trees/${revision}?recursive=1").GetAwaiter().GetResult() | ConvertFrom-Json
                    if ($tree.truncated) { throw 'Truncated upstream tree' }
                    $trees[$key] = $tree
                } catch {
                    # Some archived upstreams reject API access while their
                    # immutable raw files remain available. Probe only known
                    # license filenames at the exact packaged revision.
                    $rawFiles = @(
                        foreach ($name in @('LICENSE','LICENSE-MIT','LICENSE-APACHE','LICENSE.txt','COPYING','NOTICE')) {
                            try {
                                $url = "https://raw.githubusercontent.com/$upstream/$revision/$name"
                                $bytes = $client.GetByteArrayAsync($url).GetAwaiter().GetResult()
                                if ($bytes.Length -gt 1MB) { throw 'License file exceeds 1 MiB' }
                                [pscustomobject]@{type='blob';path=$name;size=$bytes.Length;sha=$null;raw_bytes=$bytes}
                            } catch {
                                if ($_.Exception.GetBaseException().StatusCode -ne [Net.HttpStatusCode]::NotFound) { throw }
                            }
                        }
                    )
                    $trees[$key] = if ($rawFiles.Count) { [pscustomobject]@{tree=$rawFiles} } else { $null }
                }
            }
            if ($null -eq $trees[$key]) { $failures += "$($entry.name): upstream tree unavailable"; continue }
            $ancestors = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
            [void]$ancestors.Add('')
            $directory = [string]$vcs.path_in_vcs
            while ($directory) {
                [void]$ancestors.Add($directory)
                $separator = $directory.LastIndexOf('/')
                $directory = if ($separator -ge 0) { $directory.Substring(0,$separator) } else { '' }
            }
            $files = @(
                foreach ($file in ($trees[$key].tree | Sort-Object path)) {
                    if ($file.type -ne 'blob' -or $file.size -gt 1MB) { continue }
                    $separator = $file.path.LastIndexOf('/')
                    $parent = if ($separator -ge 0) { $file.path.Substring(0,$separator) } else { '' }
                    $name = $file.path.Substring($separator + 1)
                    $licenseDirectory = $parent -match '(^|/)LICENSES$' -and $ancestors.Contains(($parent -replace '(^|/)LICENSES$',''))
                    if (-not $licenseDirectory -and (-not $ancestors.Contains($parent) -or $name -notmatch '(?i)(^|[._-])(licen[cs]e|copying|notice|copyright|unlicense|ofl|ufl)([._-]|$)')) { continue }
                    $encodedPath = ($file.path -split '/' | ForEach-Object { [Uri]::EscapeDataString($_) }) -join '/'
                    $url = "https://raw.githubusercontent.com/$upstream/$revision/$encodedPath"
                    $bytes = if ($null -ne $file.raw_bytes) { $file.raw_bytes } else { $client.GetByteArrayAsync($url).GetAwaiter().GetResult() }
                    $header = [Text.Encoding]::ASCII.GetBytes("blob $($bytes.Length)`0")
                    $blob = [byte[]]::new($header.Length + $bytes.Length)
                    [Array]::Copy($header,0,$blob,0,$header.Length)
                    [Array]::Copy($bytes,0,$blob,$header.Length,$bytes.Length)
                    $gitHash = [Convert]::ToHexString([Security.Cryptography.SHA1]::HashData($blob)).ToLowerInvariant()
                    if ($file.sha -and $gitHash -ne $file.sha) { throw 'Upstream license blob hash mismatch' }
                    $text = [Text.UTF8Encoding]::new($false,$true).GetString($bytes).Replace("`r`n","`n")
                    $digest = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData([Text.Encoding]::UTF8.GetBytes($text))).ToLowerInvariant()
                    $texts[$digest] = $text
                    [ordered]@{path=$file.path;sha256=$digest;origin_url=$url}
                }
            )
            if (-not $files.Count) { $failures += "$($entry.name): no license file found in package ancestors"; continue }
            [ordered]@{name=$entry.name;version=$entry.version;revision=$revision;files=@($files)}
        }
    )
    $result = [ordered]@{
        schema_version=1
        packages=$packages
        texts=@($texts.Keys | Sort-Object | ForEach-Object { [ordered]@{sha256=$_;text=$texts[$_]} })
        unresolved=$failures
    }
    $path=Join-Path $repository 'assets/licenses/upstream.json'
    [IO.File]::WriteAllText($path, (($result|ConvertTo-Json -Depth 12).Replace("`r`n","`n")+"`n"), [Text.UTF8Encoding]::new($false))
    [pscustomobject]@{Packages=$packages.Count;Texts=$texts.Count;Unresolved=$failures.Count}
    $failures | Write-Output
} finally {
    $client.Dispose()
    $apiClient.DefaultRequestHeaders.Authorization = $null
    $apiClient.Dispose()
    Pop-Location
}
