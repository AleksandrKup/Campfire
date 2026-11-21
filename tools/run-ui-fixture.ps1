param(
    [ValidatePattern('^[A-Za-z0-9_-]{1,32}$')][string]$FixtureName = 'smoke',
    [ValidateSet(1, 2)][int]$Slot = 1,
    [string]$TargetDirectory,
    [ValidateSet('debug', 'release')][string]$BuildProfile = 'debug',
    [ValidateSet('standard', 'layout', 'attachments', 'gallery', 'admission', 'invitations', 'tiles', 'history', 'import', 'people', 'retention', 'unread', 'message-changes', 'reactions', 'global-keys', 'storage', 'stream-window', 'overlay', 'client-codec')][string]$Scenario = 'standard',
    [switch]$Wait
)
$ErrorActionPreference = 'Stop'
$testName = switch ($Scenario) {
    'client-codec' { 'media::video_gl::tests::client_stream::capture_decode_and_present_a_private_4k_window' }
    'layout' { 'app::layout_fixture::responsive_interface_layout_ui_fixture' }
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
    'reactions' { 'app::reactions::ui_fixture::message_reactions_ui_fixture' }
    'stream-window' { 'app::stream_window::tests::detached_stream_window_ui_fixture' }
    'overlay' { 'app::game_overlay::tests::game_overlay_ui_fixture' }
    'global-keys' { 'app::shortcuts::tests::hidden_window_global_audio_shortcuts_ui_fixture' }
    default { 'isolated_portable_ui_fixture' }
}
& (Join-Path $PSScriptRoot 'run-local-tests.ps1') -Slot $Slot -FixtureName $FixtureName -TargetDirectory $TargetDirectory -BuildProfile $BuildProfile -TestArguments @('--exact', $testName, '--ignored', '--nocapture') -NoWait:(-not $Wait)
