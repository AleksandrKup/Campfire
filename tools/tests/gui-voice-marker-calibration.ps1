$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot '../load-gui-voice-meter.ps1')
$meter = [IO.File]::ReadAllText((Join-Path $PSScriptRoot '../measure-gui-voice.cs'))
$calibration = [IO.File]::ReadAllText((Join-Path $PSScriptRoot 'gui-voice-marker-calibration.cs'))

$meterType = Import-CampfireVoiceMeterType -Source $meter
if ($meterType -ne (Import-CampfireVoiceMeterType -Source $meter)) {
    throw 'Repeated load returned a different type for the same voice meter source'
}
$changedMeter = $meter + "`n// Different source for the cache verification."
if ($meterType -eq (Import-CampfireVoiceMeterType -Source $changedMeter)) {
    throw 'The changed voice meter source reused the old type'
}

$calibrationType = Import-CampfireVoiceMeterType -Source @($meter, $calibration) -ClassName 'CampfireGuiVoiceCalibration'
$calibrationType::Run()
if ($calibrationType -ne (Import-CampfireVoiceMeterType -Source @($meter, $calibration) -ClassName 'CampfireGuiVoiceCalibration')) {
    throw 'Repeated load returned a different type for the same calibration source'
}
if ($meterType -ne (Import-CampfireVoiceMeterType -Source $meter)) {
    throw 'Calibration replaced the loaded measurement type'
}
Write-Output 'PASS: repeated voice meter loading, source changes and 6 synthetic calibrations'
