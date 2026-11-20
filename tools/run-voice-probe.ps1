param(
    [Parameter(Mandatory)][ValidateSet('initiator', 'responder')][string]$Role,
    [Parameter(Mandatory)][ValidatePattern('^[A-Za-z0-9_-]{1,16}$')][string]$RunId,
    [Parameter(Mandatory)][string]$SettingsPath,
    [string]$TargetDirectory,
    [ValidatePattern('^[a-fA-F0-9]{40}$')][string]$ExpectedRevision,
    [string]$PeerReportPath
)
$ErrorActionPreference = 'Stop'
$Role = $Role.ToLowerInvariant()
$projectRoot = Split-Path -Parent $PSScriptRoot
$profilePath = (Resolve-Path -LiteralPath $SettingsPath).Path
if ($PeerReportPath) {
    $PeerReportPath = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($PeerReportPath)
}
if (-not $TargetDirectory) { $TargetDirectory = Join-Path $projectRoot 'target' }
$buildTarget = [IO.Path]::GetFullPath($TargetDirectory)
if ($buildTarget.TrimEnd('\', '/') -eq [IO.Path]::GetPathRoot($buildTarget).TrimEnd('\', '/')) {
    throw 'A drive root cannot be used as Cargo target'
}
$projectTarget = [IO.Path]::GetFullPath((Join-Path $projectRoot 'target'))
if ($buildTarget -ne $projectTarget -and -not (Test-Path -LiteralPath (Join-Path $buildTarget '.rustc_info.json') -PathType Leaf)) {
    throw 'A shared TargetDirectory must be an existing Cargo target with .rustc_info.json'
}
Push-Location -LiteralPath $projectRoot
$previous = @{}
$runnerLock = $null
foreach ($name in 'CAMPFIRE_PROBE_ROLE', 'CAMPFIRE_PROBE_RUN', 'CAMPFIRE_PROBE_SETTINGS', 'CAMPFIRE_PROBE_LOCAL', 'CAMPFIRE_PROBE_REVISION') {
    $previous[$name] = [Environment]::GetEnvironmentVariable($name, 'Process')
}
try {
    $revision = & git rev-parse HEAD
    if ($LASTEXITCODE -ne 0) { throw 'Source revision unavailable' }
    if ($ExpectedRevision -and $revision -ine $ExpectedRevision) {
        throw "Current revision $revision does not match $ExpectedRevision"
    }
    $dirty = & git status --porcelain --untracked-files=no
    if ($LASTEXITCODE -ne 0 -or $dirty) { throw 'Use a clean worktree for a reproducible peer probe' }
    $runDirectory = Join-Path $projectRoot "target\voice-probe-bin\$RunId\$Role"
    New-Item -ItemType Directory -Path $runDirectory -Force | Out-Null
    $runnerLock = [IO.File]::Open((Join-Path $runDirectory 'run.lock'), 'OpenOrCreate', 'ReadWrite', 'None')
    # The absolute directory is verified above. Clean only this package's release
    # artifacts, retaining dependency caches and all probe profiles/results.
    & cargo clean --package campfire --release --target-dir $buildTarget
    if ($LASTEXITCODE -ne 0) { throw 'Campfire package artifact cleanup failed' }
    $artifacts = & cargo test --release --locked --no-run --message-format=json --target-dir $buildTarget
    if ($LASTEXITCODE -ne 0) { throw 'Voice probe compilation failed' }
    $testExecutable = $null
    foreach ($line in $artifacts) {
        $item = $line | ConvertFrom-Json
        if ($item.reason -eq 'compiler-artifact' -and $item.profile.test -and $item.target.name -eq 'campfire' -and $item.executable) {
            $testExecutable = $item.executable
        }
    }
    if (-not $testExecutable) { throw 'Compiled test executable not found' }
    # Separate copy avoids locking the shared Cargo target while waiting for peer.
    $runner = Join-Path $runDirectory 'Campfire-voice-probe.exe'
    Copy-Item -LiteralPath $testExecutable -Destination $runner -Force
    $listOutput = Join-Path $runDirectory 'tests.log'
    $listError = Join-Path $runDirectory 'tests.stderr.log'
    $list = Start-Process -FilePath $runner -ArgumentList @('--list') -WindowStyle Hidden -RedirectStandardOutput $listOutput -RedirectStandardError $listError -Wait -PassThru
    if ($list.ExitCode -ne 0 -or -not ((Get-Content -LiteralPath $listOutput) -contains 'voice_probe::peer_voice_probe: test')) {
        throw 'Selected executable does not contain the peer voice test'
    }
    $resultPath = Join-Path $projectRoot "target\voice-probe\$RunId\$Role\result.json"
    if (Test-Path -LiteralPath $resultPath) { Remove-Item -LiteralPath $resultPath }
    $env:CAMPFIRE_PROBE_ROLE = $Role
    $env:CAMPFIRE_PROBE_RUN = $RunId
    $env:CAMPFIRE_PROBE_SETTINGS = $profilePath
    $env:CAMPFIRE_PROBE_LOCAL = '0'
    $env:CAMPFIRE_PROBE_REVISION = $revision
    $stdout = Join-Path $runDirectory 'stdout.log'
    $stderr = Join-Path $runDirectory 'stderr.log'
    Write-Output "Running voice probe $Role ($RunId); waiting for its actual exit."
    $probe = Start-Process -FilePath $runner -ArgumentList @('--exact', 'voice_probe::peer_voice_probe', '--ignored', '--nocapture') -WindowStyle Hidden -RedirectStandardOutput $stdout -RedirectStandardError $stderr -Wait -PassThru
    Get-Content -LiteralPath $stdout, $stderr
    if ($probe.ExitCode -ne 0) { throw 'Voice probe failed; inspect its result and error' }
    if (-not (Test-Path -LiteralPath $resultPath -PathType Leaf)) { throw 'Probe exited without a fresh result' }
    $result = Get-Content -LiteralPath $resultPath -Raw | ConvertFrom-Json
    if ($result.schema_version -ne 1 -or $result.passed -ne $true -or
        $result.run -cne $RunId -or $result.role -cne $Role -or $result.revision -ine $revision) {
        throw 'Probe result does not match the requested run, role and revision'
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
    if ($runnerLock) { $runnerLock.Dispose() }
    foreach ($name in $previous.Keys) { [Environment]::SetEnvironmentVariable($name, $previous[$name], 'Process') }
    Pop-Location
}
