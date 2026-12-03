#[test]
fn failed_devices_retry_without_notice_flood_and_old_callbacks_are_isolated() {
    campfire_audio::test_support::device_recovery::failed_devices_retry_without_notice_flood_and_old_callbacks_are_isolated();
}

#[test]
#[ignore = "Opens the default output device; no microphone, network or audible samples"]
fn failed_output_reopens_same_device_preserving_mixer_and_screen_subscription() -> anyhow::Result<()>
{
    campfire_audio::test_support::failed_output_reopens_same_device_preserving_mixer_and_screen_subscription()
}

#[test]
#[ignore = "Opens default audio devices with CAMPFIRE_TEST_MICROPHONE=1; captured audio is discarded"]
fn failed_microphone_reopens_without_changing_mute_or_capture_processing() -> anyhow::Result<()> {
    campfire_audio::test_support::failed_microphone_reopens_without_changing_mute_or_capture_processing()
}
