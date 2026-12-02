use campfire_infrastructure::game_activity::test_support;

#[test]
fn default_is_private_and_preferences_round_trip_without_publishing_a_path() {
    test_support::default_is_private_and_preferences_round_trip_without_publishing_a_path();
}

#[test]
fn disabling_hiding_changing_or_stale_probe_results_cannot_publish_the_old_game() {
    test_support::disabling_hiding_changing_or_stale_probe_results_cannot_publish_the_old_game();
}

#[test]
fn native_detection_matches_only_the_selected_image_in_the_current_session() {
    test_support::native_detection_matches_only_the_selected_image_in_the_current_session();
}

#[test]
fn disabled_or_hidden_activity_does_not_start_a_process_probe() {
    test_support::disabled_or_hidden_activity_does_not_start_a_process_probe();
}

#[test]
fn detection_errors_publish_once_and_clear_without_a_game_title_change() {
    test_support::detection_errors_publish_once_and_clear_without_a_game_title_change();
}

#[cfg(windows)]
#[test]
fn steam_needs_no_executable_and_never_republishes_a_cancelled_probe() {
    test_support::steam_needs_no_executable_and_never_republishes_a_cancelled_probe();
}

#[test]
fn asynchronous_probe_publishes_and_disabling_clears_activity() {
    test_support::asynchronous_probe_publishes_and_disabling_clears_activity();
}

#[test]
fn closing_activity_does_not_wait_for_a_blocked_filesystem_probe() {
    test_support::closing_activity_does_not_wait_for_a_blocked_filesystem_probe();
}

#[cfg(windows)]
#[test]
fn reports_only_a_confirmed_game_from_the_same_live_steam_session() -> anyhow::Result<()> {
    campfire_infrastructure::game_activity::reports_only_a_confirmed_game_from_the_same_live_steam_session(&crate::storage::test_fixture_root())
}
