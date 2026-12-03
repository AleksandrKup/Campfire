use campfire_audio::test_support::{limiter, voice_inbox, voice_output};

#[test]
fn busy_playback_controls_do_not_silence_voice() {
    voice_inbox::busy_playback_controls_do_not_silence_voice();
}

#[test]
fn a_busy_output_preserves_received_voice_until_the_next_callback() {
    voice_inbox::a_busy_output_preserves_received_voice_until_the_next_callback();
}

#[test]
fn queued_voice_cannot_return_after_reset_removal_or_deafen() {
    voice_inbox::queued_voice_cannot_return_after_reset_removal_or_deafen();
}

#[test]
fn an_overloaded_inbox_recovers_recent_audio_without_seconds_of_backlog() {
    voice_inbox::an_overloaded_inbox_recovers_recent_audio_without_seconds_of_backlog();
}

#[test]
fn volume_edits_preserve_pending_speech_and_apply_gain_at_playout() {
    voice_inbox::volume_edits_preserve_pending_speech_and_apply_gain_at_playout();
}

#[test]
fn peak_protection_limits_boost_on_already_loud_voice() {
    voice_inbox::peak_protection_limits_boost_on_already_loud_voice();
}

#[test]
fn unmuting_does_not_replay_speech_queued_before_or_during_mute() {
    voice_inbox::unmuting_does_not_replay_speech_queued_before_or_during_mute();
}

#[test]
fn playback_preserves_voice_tones_without_audible_resampling_images() {
    voice_inbox::playback_preserves_voice_tones_without_audible_resampling_images();
}

#[test]
fn peak_limiter_preserves_waveforms_and_recovers_after_silence() {
    limiter::peak_limiter_preserves_waveforms_and_recovers_after_silence();
}

#[test]
fn low_rate_output_rejects_aliases_and_an_empty_history_is_silent() {
    voice_output::low_rate_output_rejects_aliases_and_an_empty_history_is_silent();
}

#[test]
fn a_bursting_or_repeated_source_cannot_evict_other_speakers() {
    voice_inbox::a_bursting_or_repeated_source_cannot_evict_other_speakers();
}
#[test]
fn voice_cleanup_revokes_drained_packets_and_preserves_screen_audio() {
    voice_inbox::voice_cleanup_revokes_drained_packets_and_preserves_screen_audio();
}
#[test]
fn inbox_deduplicates_before_and_after_drain_without_rejecting_reordering() {
    voice_inbox::inbox_deduplicates_before_and_after_drain_without_rejecting_reordering();
}
