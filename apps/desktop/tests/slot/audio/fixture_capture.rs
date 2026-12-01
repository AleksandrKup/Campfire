mod capture_processing {
    use campfire_audio::test_support::capture_processing;

    #[test]
    fn noise_level_can_change_live_and_off_restores_unprocessed_capture() {
        capture_processing::noise_level_can_change_live_and_off_restores_unprocessed_capture();
    }

    #[test]
    fn automatic_gain_raises_quiet_input_and_can_be_disabled_live() {
        capture_processing::automatic_gain_raises_quiet_input_and_can_be_disabled_live();
    }

    #[test]
    fn suppresses_a_delayed_copy_of_the_playback_signal() {
        capture_processing::suppresses_a_delayed_copy_of_the_playback_signal();
    }

    #[test]
    fn preserves_independent_speech_like_signal_during_double_talk() {
        capture_processing::preserves_independent_speech_like_signal_during_double_talk();
    }
}

mod voice_activation {
    use campfire_audio::test_support::voice_activation;

    #[test]
    fn quiet_background_is_rejected_and_release_survives_short_pauses() {
        voice_activation::quiet_background_is_rejected_and_release_survives_short_pauses();
    }

    #[test]
    fn configuration_roundtrip_bounds_corrupt_values() {
        voice_activation::configuration_roundtrip_bounds_corrupt_values();
    }
}

mod voice_resampler {
    #[test]
    fn exact_duration_and_reset_across_device_rates() {
        campfire_audio::test_support::voice_resampler::exact_duration_and_reset_across_device_rates(
        );
    }
}
