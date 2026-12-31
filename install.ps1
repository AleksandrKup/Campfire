param([string]$InstallDirectory = 'D:\ProgramFiles\Campfire')

$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'tools/build-paths.ps1')
$sourceExecutable = Join-Path $PSScriptRoot 'dist\Campfire.exe'
$installRoot = [IO.Path]::GetFullPath($InstallDirectory)
$installedExecutable = Join-Path $installRoot 'Campfire.exe'
if (-not (Test-Path -LiteralPath $sourceExecutable -PathType Leaf)) {
    throw 'Сначала собери приложение через build.ps1.'
}
$running = Get-Process -Name Campfire -ErrorAction SilentlyContinue |
    Where-Object { $_.Path -eq $installedExecutable }
if ($running) {
    throw "Закрой Campfire перед обновлением: $installedExecutable"
}
# Only replace the executable. Existing chats, keys and settings are preserved.
$pathMap = Get-CampfireBuildPathMap $PSScriptRoot $env:CARGO_TARGET_DIR $env:CARGO_BUILD_BUILD_DIR
$manifestPath = Join-Path $PSScriptRoot 'dist\Campfire.manifest.json'
$expectedHash = $null
if (Test-Path -LiteralPath $manifestPath -PathType Leaf) {
    $expectedHash = (Get-Content -LiteralPath $manifestPath -Raw | ConvertFrom-Json).executable_sha256
    if ($expectedHash -notmatch '^[a-fA-F0-9]{64}$') { throw 'Invalid build manifest' }
}
Copy-CampfirePortableExecutable $sourceExecutable $installedExecutable $pathMap.Keys $expectedHash
foreach ($directory in 'Chats', 'Files', 'Settings') {
    New-Item -ItemType Directory -Path (Join-Path $installRoot "DataCampfire\$directory") -Force | Out-Null
}
Write-Output $installedExecutable
