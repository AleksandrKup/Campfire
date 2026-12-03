use campfire_audio::test_support;

#[test]
fn initial_packet_loss_cannot_starve_screen_audio() {
    test_support::initial_packet_loss_cannot_starve_screen_audio();
}

#[test]
fn changing_voice_channels_clears_old_voice_but_keeps_screen_audio_notifications_and_volume() {
    test_support::changing_voice_channels_clears_old_voice_but_keeps_screen_audio_notifications_and_volume();
}

#[test]
fn notification_mute_preserves_voice_and_screen_output() {
    test_support::notification_mute_preserves_voice_and_screen_output();
}

#[test]
fn output_mixer_drains_voice_buffer_in_order_and_mute_clears_it() {
    test_support::output_mixer_drains_voice_buffer_in_order_and_mute_clears_it();
}

#[test]
fn a_device_switch_rejects_late_packets_from_retired_voice_sessions() {
    test_support::a_device_switch_rejects_late_packets_from_retired_voice_sessions();
}

#[test]
fn screen_audio_resumes_from_a_short_contiguous_run_after_a_gap() {
    test_support::screen_audio_resumes_from_a_short_contiguous_run_after_a_gap();
}

#[test]
fn screen_audio_masks_short_loss_and_reorders_packets_without_interface_polling() {
    test_support::screen_audio_masks_short_loss_and_reorders_packets_without_interface_polling();
}

#[test]
#[ignore = "Opt-in local hardware switching; microphone packets stay in memory, no network"]
fn live_devices_switch_and_invalid_choices_preserve_working_streams() -> anyhow::Result<()> {
    test_support::live_devices_switch_and_invalid_choices_preserve_working_streams()
}

#[test]
fn friends_can_be_amplified_independently_and_muted_immediately() {
    test_support::friends_can_be_amplified_independently_and_muted_immediately();
}

#[test]
fn speech_indicator_ignores_background_peaks_and_reports_fresh_voice_frames() {
    test_support::speech_indicator_ignores_background_peaks_and_reports_fresh_voice_frames();
}

#[test]
fn voice_activation_filters_packets_and_mute_clears_the_release_tail() {
    test_support::voice_activation_filters_packets_and_mute_clears_the_release_tail();
}

#[test]
fn capture_resampling_gain_clipping_and_mute_preserve_packet_format() {
    test_support::capture_resampling_gain_clipping_and_mute_preserve_packet_format();
}

#[test]
fn stream_volume_is_independent_of_voice() {
    test_support::stream_volume_is_independent_of_voice();
}

#[test]
fn a_loud_friend_at_two_hundred_percent_is_limited_after_mixing() {
    test_support::a_loud_friend_at_two_hundred_percent_is_limited_after_mixing();
}

#[test]
fn microphone_conversion_rejects_out_of_band_sound_before_opus() {
    test_support::microphone_conversion_rejects_out_of_band_sound_before_opus();
}
#[test]
fn slow_capture_processing_keeps_callback_nonblocking_and_queue_bounded() {
    test_support::slow_capture_processing_keeps_callback_nonblocking_and_queue_bounded();
}

#[test]
fn capture_worker_rejects_audio_across_a_fast_mute_transition() {
    test_support::capture_worker_rejects_audio_across_a_fast_mute_transition();
}

#[test]
fn dropping_capture_does_not_wait_for_busy_processing() {
    test_support::dropping_capture_does_not_wait_for_busy_processing();
}

#[test]
fn resumed_capture_does_not_replay_pre_mute_opus_history() {
    test_support::resumed_capture_does_not_replay_pre_mute_opus_history();
}

#[test]
fn capture_queue_overflow_signals_a_fresh_opus_session() {
    test_support::capture_queue_overflow_signals_a_fresh_opus_session();
}
