param([string]$InstallDirectory = 'D:\ProgramFiles\Campfire')

$ErrorActionPreference = 'Stop'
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
New-Item -ItemType Directory -Path $installRoot -Force | Out-Null
# Only replace the executable. Existing chats, keys and settings are preserved.
Copy-Item -LiteralPath $sourceExecutable -Destination $installedExecutable -Force
foreach ($directory in 'Chats', 'Files', 'Settings') {
    New-Item -ItemType Directory -Path (Join-Path $installRoot "DataCampfire\$directory") -Force | Out-Null
}
$sourceHash = (Get-FileHash -LiteralPath $sourceExecutable -Algorithm SHA256).Hash
$installedHash = (Get-FileHash -LiteralPath $installedExecutable -Algorithm SHA256).Hash
if ($sourceHash -ne $installedHash) { throw 'Не совпала контрольная сумма установленного EXE.' }
Write-Output $installedExecutable
