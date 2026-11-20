param(
    [Parameter(Mandatory)][string]$InitiatorReportPath,
    [Parameter(Mandatory)][string]$ResponderReportPath,
    [Parameter(Mandatory)][ValidatePattern('^[A-Za-z0-9_-]{1,16}$')][string]$RunId,
    [Parameter(Mandatory)][ValidatePattern('^[a-fA-F0-9]{40}$')][string]$Revision
)
$ErrorActionPreference = 'Stop'

function Test-Measurement($Value, [double]$Minimum) {
    if ($Value -isnot [int] -and $Value -isnot [long] -and $Value -isnot [double]) {
        return $false
    }
    return -not [double]::IsNaN($Value) -and -not [double]::IsInfinity($Value) -and $Value -ge $Minimum
}

function Read-PeerReport([string]$Path, [string]$Role) {
    $file = Get-Item -LiteralPath $Path
    if ($file -isnot [IO.FileInfo] -or $file.Length -gt 16384) {
        throw "Invalid $Role report file"
    }
    $report = Get-Content -LiteralPath $file.FullName -Raw | ConvertFrom-Json
    if ($report -isnot [pscustomobject] -or $report.schema_version -ne 1 -or
        $report.run -cne $RunId -or $report.role -cne $Role -or $report.revision -ine $Revision) {
        throw "Wrong schema, run, role or revision in the $Role report"
    }
    if ($report.passed -isnot [bool] -or -not $report.passed -or
        $report.clean_build -isnot [bool] -or -not $report.clean_build) {
        throw "The $Role probe did not complete successfully on the requested clean build"
    }
    if ($report.version -isnot [string] -or [string]::IsNullOrWhiteSpace($report.version) -or
        $report.packet_session -isnot [string] -or $report.packet_session -cnotmatch '^[a-f0-9]{16}$' -or
        $report.network_mode -cnotin @('internet', 'local_network', 'loopback') -or $report.expected -ne 100 -or
        ($report.received -isnot [int] -and $report.received -isnot [long]) -or
        $report.received -lt 95 -or $report.received -gt $report.expected) {
        throw "Invalid voice transport result from $Role"
    }
    if ($report.capture_mode -cne 'process_output' -or
        $report.microphone_opened -isnot [bool] -or $report.microphone_opened -or
        $report.tone_hz -ne 997 -or -not (Test-Measurement $report.tone_score 0) -or
        -not (Test-Measurement $report.rms 0) -or $report.tone_score -le 0.1 -or $report.rms -le 0.0001) {
        throw "Invalid process-output result from $Role"
    }
    $report
}

$initiator = Read-PeerReport $InitiatorReportPath 'initiator'
$responder = Read-PeerReport $ResponderReportPath 'responder'
if ($initiator.packet_session -cne $responder.packet_session -or
    $initiator.version -cne $responder.version -or
    $initiator.network_mode -cne $responder.network_mode) {
    throw 'The reports describe different voice probe sessions, versions or network modes'
}
if (-not (Test-Measurement $initiator.roundtrip_p50_ms 0) -or
    -not (Test-Measurement $initiator.roundtrip_p95_ms $initiator.roundtrip_p50_ms)) {
    throw 'Invalid initiator roundtrip measurements'
}

[pscustomobject]@{
    RunId = $RunId
    Revision = $initiator.revision
    Version = $initiator.version
    NetworkMode = $initiator.network_mode
    CaptureMode = $initiator.capture_mode
    MicrophoneOpened = $false
    InitiatorPackets = $initiator.received
    ResponderPackets = $responder.received
    ExpectedPackets = $initiator.expected
    RoundtripP95Milliseconds = $initiator.roundtrip_p95_ms
}
