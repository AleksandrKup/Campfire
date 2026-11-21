param(
    [Parameter(Mandatory)][ValidateSet('initiator', 'responder')][string]$Role,
    [Parameter(Mandatory)][ValidatePattern('^[A-Za-z0-9_-]{1,16}$')][string]$RunId,
    [Parameter(Mandatory)][string]$SettingsPath,
    [ValidateSet(1, 2)][int]$Slot = 1,
    [string]$TargetDirectory,
    [ValidatePattern('^[a-fA-F0-9]{40}$')][string]$ExpectedRevision,
    [string]$PeerReportPath,
    [ValidateSet('internet', 'local_network')][string]$NetworkMode = 'internet'
)
$ErrorActionPreference = 'Stop'
$Role = $Role.ToLowerInvariant()
$NetworkMode = $NetworkMode.ToLowerInvariant()
$projectRoot = Split-Path -Parent $PSScriptRoot
$profilePath = (Resolve-Path -LiteralPath $SettingsPath).Path
if ($PeerReportPath) {
    $PeerReportPath = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($PeerReportPath)
}
$revision = & git -C $projectRoot rev-parse HEAD
if ($LASTEXITCODE -ne 0) { throw 'Source revision unavailable' }
if ($ExpectedRevision -and $revision -ine $ExpectedRevision) {
    throw "Current revision $revision does not match $ExpectedRevision"
}
$dirty = & git -C $projectRoot status --porcelain --untracked-files=no
if ($LASTEXITCODE -ne 0 -or $dirty) { throw 'Use a clean worktree for a reproducible peer probe' }

$previous = @{}
foreach ($name in 'CAMPFIRE_PROBE_ROLE', 'CAMPFIRE_PROBE_RUN', 'CAMPFIRE_PROBE_SETTINGS', 'CAMPFIRE_PROBE_NETWORK_MODE', 'CAMPFIRE_PROBE_REVISION') {
    $previous[$name] = [Environment]::GetEnvironmentVariable($name, 'Process')
}
try {
    $env:CAMPFIRE_PROBE_ROLE = $Role
    $env:CAMPFIRE_PROBE_RUN = $RunId
    $env:CAMPFIRE_PROBE_SETTINGS = $profilePath
    $env:CAMPFIRE_PROBE_NETWORK_MODE = $NetworkMode
    $env:CAMPFIRE_PROBE_REVISION = $revision
    $runner = & (Join-Path $PSScriptRoot 'run-local-tests.ps1') -Slot $Slot -FixtureName "voice-$RunId-$Role" `
        -TargetDirectory $TargetDirectory -BuildProfile release `
        -TestArguments @('--exact', 'voice_probe::peer_voice_probe', '--ignored', '--nocapture') | ForEach-Object {
            if ($_ -is [pscustomobject] -and $_.PSObject.Properties['DataDirectory']) { $_ }
            else { Write-Host $_ }
        }
    if (-not $runner) { throw 'The stable runner did not return its probe profile' }
    $resultPath = Join-Path $runner.DataDirectory 'Settings\Diagnostics\voice-probe-result.json'
    if (-not (Test-Path -LiteralPath $resultPath -PathType Leaf)) { throw 'Probe exited without a fresh result' }
    $result = Get-Content -LiteralPath $resultPath -Raw | ConvertFrom-Json
    if ($result.schema_version -ne 1 -or $result.passed -ne $true -or
        $result.run -cne $RunId -or $result.role -cne $Role -or $result.revision -ine $revision -or
        $result.network_mode -cne $NetworkMode) {
        throw 'Probe result does not match the requested run, role, revision and network mode'
    }
    Write-Output "Local report: $resultPath"
    if ($PeerReportPath) {
        $reports = @{RunId = $RunId; Revision = $revision}
        if ($Role -eq 'initiator') {
            $reports.InitiatorReportPath = $resultPath
            $reports.ResponderReportPath = $PeerReportPath
        } else {
            $reports.InitiatorReportPath = $PeerReportPath
            $reports.ResponderReportPath = $resultPath
        }
        & (Join-Path $PSScriptRoot 'compare-voice-probe.ps1') @reports
    }
} finally {
    foreach ($name in $previous.Keys) {
        $value = $previous[$name]
        if ($null -eq $value) {
            Remove-Item -LiteralPath "Env:$name" -ErrorAction SilentlyContinue
        } else {
            [Environment]::SetEnvironmentVariable($name, $value, 'Process')
        }
    }
}
