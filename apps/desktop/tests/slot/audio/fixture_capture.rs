mod noise_strength {
    use campfire_audio::test_support::{noise_strength, rnnoise};

    #[test]
    fn sonora_full_strength_matches_upstream() {
        noise_strength::sonora_full_strength_matches_upstream_and_default_apm();
    }

    #[test]
    fn sonora_intermediate_strength_keeps_history() {
        noise_strength::sonora_intermediate_strength_is_monotonic_and_keeps_history();
    }

    #[test]
    fn sonora_strength_survives_reinitialization() {
        noise_strength::sonora_strength_survives_stream_reinitialization();
    }

    #[test]
    fn off_bypasses_capture_exactly() {
        noise_strength::noise_off_bypasses_capture_bit_exactly();
    }

    #[test]
    fn neural_zero_strength_keeps_frame_alignment() {
        noise_strength::neural_zero_strength_keeps_frame_alignment();
    }

    #[test]
    fn neural_capture_strength_is_monotonic_and_switches_live() {
        noise_strength::neural_capture_strength_is_monotonic_and_switches_live();
    }

    #[test]
    fn neural_reactivation_and_history_clear_discard_buffered_audio() {
        noise_strength::neural_reactivation_and_history_clear_discard_buffered_audio();
    }

    #[test]
    fn rnnoise_full_strength_matches_upstream() {
        rnnoise::full_strength_matches_upstream().unwrap();
    }

    #[test]
    fn rnnoise_intermediate_strength_preserves_alignment() {
        rnnoise::intermediate_strength_preserves_frame_alignment().unwrap();
    }

    #[test]
    fn rnnoise_strength_ramps_without_reset() {
        rnnoise::strength_ramps_and_preserves_model_state().unwrap();
    }

    #[test]
    fn rnnoise_invalid_input_is_bounded() {
        rnnoise::invalid_input_is_bounded_and_state_is_send().unwrap();
    }
}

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
