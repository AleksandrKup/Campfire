param(
    [ValidateSet(1, 2)][int]$Slot = 1,
    [ValidatePattern('^[A-Za-z0-9_-]{1,32}$')][string]$FixtureName = 'ordinary',
    [string]$ProjectDirectory,
    [string]$TargetDirectory,
    [ValidateSet('debug', 'release')][string]$BuildProfile = 'debug',
    [ValidateSet('quick', 'full')][string]$Suite = 'quick',
    [string[]]$TestArguments = @(),
    [switch]$IcedFixture,
    [switch]$NoWait,
    [ValidatePattern('^[A-Za-z0-9_-]{1,64}$')][string]$Package = 'campfire'
)
$ErrorActionPreference = 'Stop'
if ($IcedFixture -and $TestArguments.Count) { throw 'The Iced fixture takes no libtest arguments' }
if ($IcedFixture -and $Package -cne 'campfire') { throw 'The Iced fixture requires the campfire package' }
$buildKind = if ($IcedFixture) { 'iced-fixture' } else { 'libtest' }
$targetKind = if ($IcedFixture) { 'bin' } elseif ($Package -ceq 'campfire') { 'test' } else { 'lib' }
$scriptProject = Split-Path -Parent $PSScriptRoot
$projectRoot = if ($ProjectDirectory) { [IO.Path]::GetFullPath($ProjectDirectory) } else { $scriptProject }
. (Join-Path $PSScriptRoot 'test-suites.ps1')
. (Join-Path $PSScriptRoot 'test-runner-build.ps1')
$quickCount = 0
if (-not $IcedFixture -and $Package -ceq 'campfire' -and -not $TestArguments.Count -and $Suite -ceq 'quick') {
    $quickTests = @(Get-CampfireQuickTests (Join-Path $projectRoot 'tools/quick-tests.json'))
    $TestArguments = @('--exact') + $quickTests
    $quickCount = $quickTests.Count
    Write-Output "Quick checks: $quickCount tests; use -Suite full for the complete ordinary suite."
}
$commonGit = (git -C $projectRoot rev-parse --path-format=absolute --git-common-dir).Trim()
if ($LASTEXITCODE) { throw 'Cannot locate the common repository directory' }
$scriptCommonGit = (git -C $scriptProject rev-parse --path-format=absolute --git-common-dir).Trim()
if ($LASTEXITCODE -or [IO.Path]::GetFullPath($commonGit) -ne [IO.Path]::GetFullPath($scriptCommonGit)) { throw 'The selected worktree must belong to this repository' }
$canonicalProject = Split-Path -Parent $commonGit
$runnerRoot = [IO.Path]::GetFullPath((Join-Path $canonicalProject 'target\ui-fixtures'))
$slotDirectory = Join-Path $runnerRoot "slot-$Slot"
$runner = Join-Path $slotDirectory 'Campfire-test.exe'
if (-not $TargetDirectory) { $TargetDirectory = Join-Path $canonicalProject 'target' }
$buildTarget = [IO.Path]::GetFullPath($TargetDirectory)
if ($buildTarget.TrimEnd('\', '/') -eq [IO.Path]::GetPathRoot($buildTarget).TrimEnd('\', '/')) { throw 'A drive root cannot be used as Cargo target' }
if ($buildTarget -ne [IO.Path]::GetFullPath((Join-Path $canonicalProject 'target')) -and -not (Test-Path -LiteralPath (Join-Path $buildTarget '.rustc_info.json'))) { throw 'Custom target must already be a Cargo target' }
if ($IcedFixture) {
    # A feature-enabled `--bin campfire` would otherwise replace the ordinary executable.
    $buildTarget = Join-Path $buildTarget 'iced-fixture-build'
}
New-Item -ItemType Directory -Path $buildTarget -Force | Out-Null
New-Item -ItemType Directory -Path $slotDirectory -Force | Out-Null
$slotLock = [IO.File]::Open((Join-Path $slotDirectory 'runner.lock'), [IO.FileMode]::OpenOrCreate, [IO.FileAccess]::ReadWrite, [IO.FileShare]::None)
$previousRunnerRoot = $env:CAMPFIRE_TEST_RUNNER_ROOT
$previousProfile = $env:CAMPFIRE_TEST_PROFILE
$buildLock = $null
Push-Location -LiteralPath $projectRoot
try {
    $running = Get-CimInstance Win32_Process -Filter "name='Campfire-test.exe'" | Where-Object { $_.ExecutablePath -eq $runner }
    if ($running) { throw "Test slot $Slot is already running; its executable will not be replaced" }
    $buildLock = [IO.File]::Open((Join-Path $buildTarget 'campfire-test-build.lock'), [IO.FileMode]::OpenOrCreate, [IO.FileAccess]::ReadWrite, [IO.FileShare]::None)
    $env:CAMPFIRE_TEST_RUNNER_ROOT = $runnerRoot
    $env:CAMPFIRE_TEST_PROFILE = $FixtureName
    $metadata = cargo metadata --locked --no-deps --format-version 1
    if ($LASTEXITCODE) { throw 'Cannot resolve the test package in the workspace' }
    $workspace = $metadata | ConvertFrom-Json
    $packages = @($workspace.packages | Where-Object { $_.name -ceq $Package -and $workspace.workspace_members -ccontains $_.id })
    if ($packages.Count -ne 1) { throw "Expected one workspace package named $Package" }
    $selectedPackage = $packages[0]
    $targets = @($selectedPackage.targets | Where-Object { $_.kind -ccontains $targetKind -and ($IcedFixture -or $_.test) -and ($targetKind -ne 'test' -or $_.name -ceq 'slot') -and ($targetKind -ne 'bin' -or $_.name -ceq 'campfire') })
    if ($targets.Count -ne 1) { throw "Expected one $targetKind test target in $Package" }
    $selectedTarget = $targets[0]
    $head = (git rev-parse HEAD).Trim()
    $stampPath = Join-Path $buildTarget "$Package-test-source.json"
    $stamp = $null
    if (Test-Path -LiteralPath $stampPath) {
        try { $stamp = Get-Content -LiteralPath $stampPath -Raw | ConvertFrom-Json } catch { $stamp = $null }
    }
    $owner = Get-CampfireTestPackageOwner $stamp $BuildProfile
    if (-not $owner -or $owner.project -ne $projectRoot) {
        Clear-CampfireTestPackage $buildTarget $BuildProfile $Package
    }
    $build = if ($IcedFixture) { @('build', '--features', 'ui-fixture') } else { @('test', '--no-run') }
    $build += @('--package', $Package, '--locked', '--message-format=json', '--target-dir', $buildTarget)
    if ($targetKind -eq 'lib') { $build += '--lib' } else { $build += @("--$targetKind", $selectedTarget.name) }
    if ($BuildProfile -eq 'release') { $build += '--release' }
    $timer = [Diagnostics.Stopwatch]::StartNew()
    if ($BuildProfile -eq 'release') {
        . (Join-Path $PSScriptRoot 'build-paths.ps1')
        # --target-dir overrides the default metadata paths, but a separate
        # build directory can still hold generated Rust sources.
        $separateBuild = if ($workspace.build_directory -ne $workspace.target_directory) { $workspace.build_directory }
        $pathMap = Get-CampfireBuildPathMap $projectRoot $buildTarget $separateBuild
        $messages = @(Invoke-CampfireWindowsCargo $pathMap $build)
    } else {
        $messages = @(cargo @build)
        if ($LASTEXITCODE) { throw 'Test compilation failed' }
    }
    $timer.Stop()
    $artifacts = @(
        foreach ($line in $messages) {
            $artifact = $line | ConvertFrom-Json
            if ($artifact.reason -ne 'compiler-artifact' -or $artifact.package_id -cne $selectedPackage.id -or
                $artifact.target.name -cne $selectedTarget.name -or $artifact.target.kind -cnotcontains $targetKind -or
                -not $artifact.executable) { continue }
            if ($IcedFixture -and -not $artifact.profile.test -and $artifact.features -contains 'ui-fixture') { $artifact.executable }
            if (-not $IcedFixture -and $artifact.profile.test) { $artifact.executable }
        }
    )
    if ($artifacts.Count -ne 1) { throw 'Expected exactly one compiled test executable' }
    if ($IcedFixture) {
        $binary = [IO.BinaryReader]::new([IO.File]::OpenRead($artifacts[0]))
        try {
            # PE optional header's Subsystem field. A GUI fixture must never spawn a console.
            $binary.BaseStream.Position = 0x3c
            $header = $binary.ReadUInt32()
            $binary.BaseStream.Position = $header
            if ($binary.ReadUInt32() -ne 0x4550) { throw 'Invalid Windows fixture executable' }
            $binary.BaseStream.Position = $header + 92
            if ($binary.ReadUInt16() -ne 2) { throw 'Iced fixture must use the GUI subsystem' }
        } finally {
            $binary.Dispose()
        }
    }
    Set-CampfireTestPackageOwner $stampPath $projectRoot $head $BuildProfile $buildKind
    $dataDirectory = Join-Path $slotDirectory "DataCampfire\Profiles\$FixtureName\DataCampfire"
    $settings = Join-Path $dataDirectory 'Settings'
    $diagnostics = Join-Path $settings 'Diagnostics'
    New-Item -ItemType Directory -Path $diagnostics -Force | Out-Null
    $profile = Join-Path $settings 'settings.json'
    if (-not (Test-Path -LiteralPath $profile)) {
        [IO.File]::WriteAllText($profile, (@{name="Проверка $FixtureName";network_mode='local_network';close_to_tray=$false} | ConvertTo-Json), [Text.UTF8Encoding]::new($false))
    }
    Copy-Item -LiteralPath $artifacts[0] -Destination $runner -Force
    if ((Get-FileHash -LiteralPath $artifacts[0] -Algorithm SHA256).Hash -ne (Get-FileHash -LiteralPath $runner -Algorithm SHA256).Hash) { throw 'Copied test executable checksum mismatch' }
    $buildLock.Dispose()
    $buildLock = $null
    $parameters = @{FilePath=$runner;PassThru=$true;RedirectStandardOutput=(Join-Path $diagnostics 'stdout.log');RedirectStandardError=(Join-Path $diagnostics 'stderr.log')}
    if (-not $IcedFixture) {
        $listing = Start-Process -FilePath $runner -ArgumentList @('--list') -WindowStyle Hidden -Wait -PassThru -RedirectStandardOutput (Join-Path $diagnostics 'tests.log') -RedirectStandardError (Join-Path $diagnostics 'tests.stderr.log')
        if ($listing.ExitCode) { throw "Cannot list the tests in the copied runner (exit 0x$($listing.ExitCode.ToString('X8')))" }
        Assert-CampfireExactTests $TestArguments @(Get-Content -LiteralPath (Join-Path $diagnostics 'tests.log'))
        $parameters.WindowStyle = 'Hidden'
        if ($TestArguments.Count) { $parameters.ArgumentList = $TestArguments }
    }
    if (-not $NoWait) { $parameters.Wait = $true }
    $executionTimer = [Diagnostics.Stopwatch]::StartNew()
    $process = Start-Process @parameters
    if (-not $NoWait) {
        Get-Content -LiteralPath (Join-Path $diagnostics 'stdout.log') | Write-Output
        Get-Content -LiteralPath (Join-Path $diagnostics 'stderr.log') | Write-Output
        if ($process.ExitCode) { throw "Test slot $Slot failed; see its profile Diagnostics" }
        if (-not $IcedFixture) {
            Assert-CampfireTestResult (Get-Content -LiteralPath (Join-Path $diagnostics 'stdout.log') -Raw) $quickCount
        }
    }
    $executionTimer.Stop()
    [pscustomobject]@{Slot=$Slot;ProcessId=$process.Id;Executable=$runner;DataDirectory=$dataDirectory;BuildProfile=$BuildProfile;BuildSeconds=[Math]::Round($timer.Elapsed.TotalSeconds, 2);RunSeconds=$(if (-not $NoWait) {[Math]::Round($executionTimer.Elapsed.TotalSeconds, 2)});QuickChecks=$quickCount}
} finally {
    Pop-Location
    $env:CAMPFIRE_TEST_RUNNER_ROOT = $previousRunnerRoot
    $env:CAMPFIRE_TEST_PROFILE = $previousProfile
    $slotLock.Dispose()
    if ($buildLock) { $buildLock.Dispose() }
}
