use campfire_session::room_workspace::{Platform, test_support};
use std::sync::Arc;

fn desktop_platform() -> Platform {
    Platform {
        media: Arc::new(campfire_platform::room_media::DesktopMedia::default()),
        ui: Arc::new(campfire_platform::desktop_ui::DesktopUi),
        copy: Arc::new(campfire_presentation::localization::DesktopCopy),
    }
}

#[test]
#[ignore = "Requires two isolated Windows and Ubuntu fixture slots and an out-of-band comparison"]
fn paired_device_session() -> anyhow::Result<()> {
    crate::validate_ui_fixture_directory()?;
    test_support::device_handoff_pair(&crate::storage::test_fixture_root(), desktop_platform())
}

#[test]
fn device_handoff_round_trip_and_rejoin() -> anyhow::Result<()> {
    crate::validate_ui_fixture_directory()?;
    test_support::device_handoff_round_trip(
        &crate::storage::test_fixture_root(),
        desktop_platform(),
        false,
    )
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "Requires synthetic ALSA playback. Never opens a microphone"]
fn device_handoff_continues_muted_voice() -> anyhow::Result<()> {
    crate::validate_ui_fixture_directory()?;
    test_support::device_handoff_round_trip(
        &crate::storage::test_fixture_root(),
        desktop_platform(),
        true,
    )
}

#[test]
fn device_handoff_validates_staging_and_keeps_profiles_separate() -> anyhow::Result<()> {
    crate::validate_ui_fixture_directory()?;
    test_support::device_handoff_journal(&crate::storage::test_fixture_root())
}

#[test]
fn room_entry_receives_the_invitation_error_and_the_final_shared_socket_failure()
-> anyhow::Result<()> {
    crate::validate_ui_fixture_directory()?;
    let root = crate::storage::test_fixture_root();
    test_support::room_entry_receives_the_invitation_error_and_the_final_shared_socket_failure(
        &root,
        desktop_platform(),
    )
}

#[test]
fn wake_is_retained_and_coalesced_until_the_window_drains_events() {
    test_support::wake_is_retained_and_coalesced_until_the_window_drains_events();
}

#[tokio::test]
async fn diagnostics_export_keeps_live_counts_and_omits_profile_details() -> anyhow::Result<()> {
    crate::validate_ui_fixture_directory()?;
    let root = crate::storage::test_fixture_root();
    test_support::diagnostics_export_keeps_live_counts_and_omits_profile_details(
        &root,
        desktop_platform(),
    )
    .await
}

#[test]
fn dismissing_settings_invalidates_a_late_file_selection() {
    test_support::dismissing_settings_invalidates_a_late_file_selection();
}

#[test]
fn workspace_starts_without_audio_and_transmission_requires_an_open_gate() {
    test_support::workspace_starts_without_audio_and_transmission_requires_an_open_gate();
}

#[test]
fn changed_or_departed_members_discard_stale_images() {
    test_support::changed_or_departed_members_discard_stale_images();
}

#[test]
fn pending_avatar_request_retries_after_full_queue_and_waits_for_response() {
    test_support::pending_avatar_request_retries_after_full_queue_and_waits_for_response();
}

#[test]
fn closing_a_queued_monitor_cancels_it_before_devices_open() {
    test_support::closing_a_queued_monitor_cancels_it_before_devices_open();
}

#[test]
fn closed_monitor_preserves_its_terminal_status() {
    test_support::closed_monitor_preserves_its_terminal_status();
}

#[test]
fn applying_voice_preferences_preserves_the_portable_profile_format() {
    test_support::applying_voice_preferences_preserves_the_portable_profile_format();
}

#[test]
fn cleanup_retries_busy_rooms_and_releases_the_deferred_room_when_it_closes() {
    test_support::cleanup_retries_busy_rooms_and_releases_the_deferred_room_when_it_closes();
}

#[test]
fn opening_a_room_drains_already_committed_cleanup_events() {
    test_support::opening_a_room_drains_already_committed_cleanup_events();
}

#[test]
fn a_slow_event_consumer_does_not_shorten_the_cleanup_retry_delay() {
    test_support::a_slow_event_consumer_does_not_shorten_the_cleanup_retry_delay();
}

#[test]
#[ignore = "Starts the desktop video player on an isolated loopback room"]
fn restoring_a_hidden_preview_decodes_the_first_requested_keyframe() -> anyhow::Result<()> {
    crate::validate_ui_fixture_directory()?;
    crate::storage::install_fixture_host();
    test_support::restoring_a_hidden_preview_decodes_the_first_requested_keyframe(
        desktop_platform(),
        campfire_media::test_support::synthetic_red_keyframe()?,
    )
}

#[test]
fn explicit_preview_and_live_decoder_share_the_same_packet_bytes() {
    test_support::explicit_preview_and_live_decoder_share_the_same_packet_bytes();
}

#[test]
fn screen_audio_output_failure_retries_without_spam_and_recovers() {
    test_support::screen_audio_output_failure_retries_without_spam_and_recovers();
}

#[test]
fn file_catalog_keeps_media_filters_timestamps_and_old_pages() {
    test_support::file_catalog_keeps_media_filters_timestamps_and_old_pages();
}

#[test]
fn file_progress_preserves_resume_rate_and_failure_reason() {
    test_support::file_progress_preserves_resume_rate_and_failure_reason();
}

#[test]
fn file_locator_is_bounded_reuses_worker_and_discards_replaced_sessions() {
    test_support::file_locator_is_bounded_reuses_worker_and_discards_replaced_sessions();
}

#[test]
fn file_locator_error_does_not_prevent_a_later_retry() {
    test_support::file_locator_error_does_not_prevent_a_later_retry();
}

#[test]
fn upload_cancellation_preserves_other_recipients_and_snapshot_metadata() {
    campfire_networking::files::progress::upload_cancellation_preserves_other_recipients_and_snapshot_metadata();
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "Requires an explicit synthetic ALSA playback device. Opens no microphone or physical audio device"]
fn loopback_workspaces_cancel_accept_and_leave_room_calls() -> anyhow::Result<()> {
    crate::validate_ui_fixture_directory()?;
    let root = crate::storage::test_fixture_root();
    test_support::loopback_workspaces_cancel_accept_and_leave_room_calls(&root, desktop_platform())
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "Requires an explicit synthetic ALSA playback device. Opens no microphone or physical audio device"]
fn loopback_workspaces_cancel_and_confirm_private_contact_calls() -> anyhow::Result<()> {
    crate::validate_ui_fixture_directory()?;
    let root = crate::storage::test_fixture_root();
    test_support::loopback_workspaces_cancel_and_confirm_private_contact_calls(
        &root,
        desktop_platform(),
    )
}
#[test]
fn friend_avatar_restores_legacy_png_and_survives_restart_and_replacement() {
    test_support::friend_avatar_restores_legacy_png_and_survives_restart_and_replacement();
}

#[test]
fn friend_avatar_removal_and_new_delivery_win_over_pending_restore() {
    test_support::friend_avatar_removal_and_new_delivery_win_over_pending_restore();
}

#[test]
fn switching_rooms_finishes_the_previous_rooms_deletion() -> anyhow::Result<()> {
    crate::validate_ui_fixture_directory()?;
    test_support::switching_rooms_finishes_the_previous_rooms_deletion(
        &crate::storage::test_fixture_root(),
        desktop_platform(),
    )
}

#[test]
fn closing_a_room_finishes_accepted_message_changes() -> anyhow::Result<()> {
    test_support::closing_a_room_finishes_accepted_message_changes()
}

#[test]
fn installs_wait_for_unsaved_history() -> anyhow::Result<()> {
    test_support::installs_wait_for_unsaved_history(
        &crate::storage::test_fixture_root(),
        desktop_platform(),
    )
}

#[test]
fn a_blocked_context_read_never_blocks_its_caller_or_creates_parallel_readers() {
    test_support::a_blocked_context_read_never_blocks_its_caller_or_creates_parallel_readers();
}
