param(
    [ValidatePattern('^[A-Za-z0-9_-]{1,32}$')][string]$FixtureName = 'smoke',
    [ValidateSet(1, 2)][int]$Slot = 1,
    [string]$TargetDirectory,
    [ValidateSet('debug', 'release')][string]$BuildProfile = 'debug',
    [switch]$Wait
)
$ErrorActionPreference = 'Stop'
& (Join-Path $PSScriptRoot 'run-local-tests.ps1') -Slot $Slot -FixtureName $FixtureName -TargetDirectory $TargetDirectory -BuildProfile $BuildProfile -IcedFixture -NoWait:(-not $Wait)
