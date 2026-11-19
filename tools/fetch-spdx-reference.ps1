param([Parameter(Mandatory)][ValidatePattern('^[0-9a-f]{40}$')][string]$Revision)

$ErrorActionPreference = 'Stop'
$documents = @(
    foreach ($identifier in @('MIT','Apache-2.0')) {
        $url = "https://raw.githubusercontent.com/spdx/license-list-data/$Revision/json/details/$identifier.json"
        $document = Invoke-RestMethod -Uri $url
        if ($document.licenseId -ne $identifier -or -not $document.licenseText) { throw 'Unexpected SPDX reference document' }
        $text = $document.licenseText.Replace("`r`n","`n")
        [ordered]@{
            identifier=$identifier
            origin_url=$url
            sha256=[Convert]::ToHexString([Security.Cryptography.SHA256]::HashData([Text.Encoding]::UTF8.GetBytes($text))).ToLowerInvariant()
            text=$text
        }
    }
)
$path = Join-Path (Split-Path -Parent $PSScriptRoot) 'assets/licenses/reference.json'
[IO.File]::WriteAllText($path, ((@{schema_version=1;documents=$documents}|ConvertTo-Json -Depth 6).Replace("`r`n","`n")+"`n"), [Text.UTF8Encoding]::new($false))
Write-Output $path
