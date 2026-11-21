param(
    [Parameter(Mandatory)][ValidateSet(1, 2)][int]$Slot,
    [Parameter(Mandatory)][ValidatePattern('^CF (AV|GUI) ')][string]$WindowTitle,
    [ValidateRange(5, 120)][int]$Seconds = 40
)

$ErrorActionPreference = 'Stop'
$gitDirectory = (git -C $PSScriptRoot rev-parse --path-format=absolute --git-common-dir)
if ($LASTEXITCODE) { throw 'Could not resolve the Campfire test runner directory' }
$repository = Split-Path -Parent $gitDirectory
$runner = Join-Path $repository "target/ui-fixtures/slot-$Slot/Campfire-test.exe"
$expected = (Resolve-Path -LiteralPath $runner).Path
$matchingProcesses = @(Get-Process -Name 'Campfire-test' -ErrorAction SilentlyContinue |
    Where-Object { $_.Path -eq $expected -and $_.MainWindowTitle -ceq $WindowTitle })
if ($matchingProcesses.Count -ne 1) {
    throw 'Expected exactly one Campfire test GUI with this title in the selected permanent slot'
}

$testClient = $matchingProcesses[0]
try {
    $null = $testClient.Handle
    if ($testClient.HasExited) { throw 'The test GUI has already exited' }
    . (Join-Path $PSScriptRoot 'load-gui-voice-meter.ps1')
    $source = [IO.File]::ReadAllText((Join-Path $PSScriptRoot 'measure-gui-voice.cs'))
    $meterType = Import-CampfireVoiceMeterType -Source $source
    $meterType::Measure([uint32]$testClient.Id, $Seconds) | ConvertTo-Json -Compress -Depth 4
} finally {
    $testClient.Dispose()
}
