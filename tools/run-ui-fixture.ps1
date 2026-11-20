param(
    [ValidatePattern('^[A-Za-z0-9_-]{1,32}$')][string]$FixtureName = 'smoke',
    [string]$TargetDirectory,
    [ValidateSet('debug', 'release')][string]$BuildProfile = 'debug',
    [ValidateSet('standard', 'attachments', 'gallery', 'admission', 'invitations', 'tiles', 'history', 'import', 'people', 'retention', 'unread', 'message-changes', 'global-keys', 'storage', 'stream-window')][string]$Scenario = 'standard',
    [switch]$Wait
)
$ErrorActionPreference = 'Stop'
$projectRoot = Split-Path -Parent $PSScriptRoot
if (-not $TargetDirectory) { $TargetDirectory = Join-Path $projectRoot 'target' }
$buildTarget = [IO.Path]::GetFullPath($TargetDirectory)
$projectTarget = [IO.Path]::GetFullPath((Join-Path $projectRoot 'target'))
if ($buildTarget.TrimEnd('\', '/') -eq [IO.Path]::GetPathRoot($buildTarget).TrimEnd('\', '/')) { throw 'A drive root cannot be used as Cargo target' }
if ($buildTarget -ne $projectTarget -and -not (Test-Path -LiteralPath (Join-Path $buildTarget '.rustc_info.json') -PathType Leaf)) { throw 'Shared target must be an existing Cargo target' }
$fixtureRoot = Join-Path $projectRoot 'target\ui-fixtures'
$fixture = Join-Path $fixtureRoot $FixtureName
$runner = Join-Path $fixture 'Campfire-ui-test.exe'
$running = Get-CimInstance Win32_Process -Filter "name='Campfire-ui-test.exe'" | Where-Object { $_.ExecutablePath -eq $runner }
if ($running) { throw 'This GUI test profile is already open' }
Push-Location -LiteralPath $projectRoot
try {
    # Rebuild only this package; keep dependency caches and every profile.
    $cleanupArguments = @('clean', '--package', 'campfire', '--target-dir', $buildTarget)
    if ($BuildProfile -eq 'release') { $cleanupArguments += '--release' }
    cargo @cleanupArguments
    if ($LASTEXITCODE -ne 0) { throw 'Package cleanup failed' }
    $buildArguments = @('test', '--locked', '--no-run', '--message-format=json', '--target-dir', $buildTarget)
    if ($BuildProfile -eq 'release') { $buildArguments += '--release' }
    $buildTimer = [Diagnostics.Stopwatch]::StartNew()
    $messages = @(cargo @buildArguments)
    if ($LASTEXITCODE -ne 0) { throw 'GUI fixture compilation failed' }
    $buildTimer.Stop()
    $artifacts = @(
        foreach ($line in $messages) {
            $artifact = $line | ConvertFrom-Json
            if ($artifact.reason -eq 'compiler-artifact' -and $artifact.profile.test -and $artifact.target.name -eq 'campfire' -and $artifact.executable) { $artifact.executable }
        }
    )
    if ($artifacts.Count -ne 1) { throw 'Expected one compiled Campfire test executable' }
    $settings = Join-Path $fixture 'DataCampfire\Settings'
    $diagnostics = Join-Path $settings 'Diagnostics'
    New-Item -ItemType Directory -Path $diagnostics -Force | Out-Null
    $profile = Join-Path $settings 'settings.json'
    if (-not (Test-Path -LiteralPath $profile)) {
        [IO.File]::WriteAllText($profile, (@{name="Проверка интерфейса $FixtureName";close_to_tray=$false} | ConvertTo-Json), [Text.UTF8Encoding]::new($false))
    }
    Copy-Item -LiteralPath $artifacts[0] -Destination $runner -Force
    $testList = Join-Path $diagnostics 'tests.log'
    $testError = Join-Path $diagnostics 'tests.stderr.log'
    $listing = Start-Process -FilePath $runner -ArgumentList @('--list') -WindowStyle Hidden -Wait -PassThru -RedirectStandardOutput $testList -RedirectStandardError $testError
    $testName = switch ($Scenario) {
        'attachments' { 'attachment_fixture::attachment_controls_ui_fixture' }
        'gallery' { 'attachment_fixture::attachments_gallery_ui_fixture' }
        'admission' { 'app::tests::admission_controls_ui_fixture' }
        'invitations' { 'app::tests::expiring_invitations_ui_fixture' }
        'tiles' { 'app::tests::call_tile_layout_ui_fixture' }
        'history' { 'ui::chat::search::all_rooms::tests::all_history_ui_fixture' }
        'import' { 'profile_import::tests::profile_import_ui_fixture' }
        'people' { 'app::friend_requests::tests::friend_requests_ui_fixture' }
        'retention' { 'app::history_retention::tests::history_retention_confirmation_ui_fixture' }
        'unread' { 'app::unread_messages::tests::unread_messages_ui_fixture' }
        'storage' { 'app::storage_settings::tests::storage_manager_ui_fixture' }
        'message-changes' { 'app::message_changes::tests::message_changes_ui_fixture' }
        'global-keys' { 'app::shortcuts::tests::hidden_window_global_audio_shortcuts_ui_fixture' }
        'stream-window' { 'app::stream_window::tests::detached_stream_window_ui_fixture' }
        default { 'isolated_portable_ui_fixture' }
    }
    if ($listing.ExitCode -ne 0 -or -not ((Get-Content -LiteralPath $testList) -contains "${testName}: test")) { throw 'Runner does not contain the selected isolated UI fixture' }
    $arguments = @('--exact',$testName,'--ignored','--nocapture')
    $parameters = @{FilePath=$runner;ArgumentList=$arguments;WindowStyle='Hidden';PassThru=$true;RedirectStandardOutput=(Join-Path $diagnostics 'stdout.log');RedirectStandardError=(Join-Path $diagnostics 'stderr.log')}
    if ($Wait) { $parameters.Wait = $true }
    $process = Start-Process @parameters
    if ($Wait -and $process.ExitCode -ne 0) { throw 'GUI fixture failed; inspect DataCampfire/Settings/Diagnostics' }
    [pscustomobject]@{ProcessId=$process.Id;Executable=$runner;DataDirectory=(Join-Path $fixture 'DataCampfire');BuildProfile=$BuildProfile;BuildSeconds=[Math]::Round($buildTimer.Elapsed.TotalSeconds,2)}
} finally { Pop-Location }
