$ErrorActionPreference = 'Stop'
$meter = Join-Path $PSScriptRoot '../measure-gui-voice.cs'
$calibration = Join-Path $PSScriptRoot 'gui-voice-marker-calibration.cs'
Add-Type -Path @($meter, $calibration)
[CampfireGuiVoiceCalibration]::Run()
Write-Output 'PASS: 6 synthetic voice marker calibrations'
