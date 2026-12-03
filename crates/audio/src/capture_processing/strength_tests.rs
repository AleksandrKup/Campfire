use super::{CaptureProcessing, FRAME_SAMPLES, SAMPLE_RATE};
use campfire_application::voice::settings::{
    CaptureEffects, NoiseSuppression, NoiseSuppressionAlgorithm,
};
use sonora::{AudioProcessing, Config, StreamConfig, config::NoiseSuppressionLevel};

const STREAM: StreamConfig = StreamConfig::new(SAMPLE_RATE, 1);

fn stationary_noise(frame_index: usize) -> [i16; FRAME_SAMPLES] {
    let mut random = (frame_index as u32).wrapping_mul(1_664_525).wrapping_add(1);
    std::array::from_fn(|_| {
        random = random.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        ((random >> 16) as i32 % 4_000 - 2_000) as i16
    })
}

fn config() -> Config {
    Config {
        noise_suppression: Some(sonora::config::NoiseSuppression {
            level: NoiseSuppressionLevel::High,
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn processor() -> AudioProcessing {
    AudioProcessing::builder()
        .config(config())
        .capture_config(STREAM)
        .render_config(STREAM)
        .build()
}

pub fn sonora_full_strength_matches_upstream_and_default_apm() {
    sonora::noise_strength_test_support::full_strength_matches_upstream();
    let mut default_apm = processor();
    let mut full_strength = processor();
    full_strength.set_noise_suppression_strength(1.0);
    for frame_index in 0..250 {
        let input = stationary_noise(frame_index);
        let mut actual = [0; FRAME_SAMPLES];
        let mut expected = [0; FRAME_SAMPLES];
        full_strength
            .process_capture_i16(&input, &mut actual)
            .unwrap();
        default_apm
            .process_capture_i16(&input, &mut expected)
            .unwrap();
        assert_eq!(actual, expected);
    }
}

pub fn sonora_intermediate_strength_is_monotonic_and_keeps_history() {
    sonora::noise_strength_test_support::intermediate_strength_is_aligned_and_ramps_without_reset();
    let strengths = [0.0, 0.25, 0.5, 0.75, 1.0];
    let mut processors = strengths.map(|strength| {
        let mut apm = processor();
        apm.set_noise_suppression_strength(strength);
        apm
    });
    let mut energies = [0.0_f64; 5];
    for frame_index in 0..600 {
        let input = stationary_noise(frame_index);
        for (apm, energy) in processors.iter_mut().zip(&mut energies) {
            let mut output = [0; FRAME_SAMPLES];
            apm.process_capture_i16(&input, &mut output).unwrap();
            if frame_index >= 400 {
                *energy += output
                    .iter()
                    .map(|&sample| f64::from(sample).powi(2))
                    .sum::<f64>();
            }
        }
    }
    for adjacent in energies.windows(2) {
        assert!(
            adjacent[1] < adjacent[0] * 0.9,
            "strength must change the signal: {energies:?}"
        );
    }
}

pub fn sonora_strength_survives_stream_reinitialization() {
    let mut initialized_again = processor();
    initialized_again.set_noise_suppression_strength(0.37);
    initialized_again.initialize(STREAM, STREAM, STREAM, STREAM);
    let mut fresh = processor();
    fresh.set_noise_suppression_strength(0.37);
    for stage in 0..2 {
        if stage == 1 {
            initialized_again.apply_config(Config::default());
            // Setting strength while NS is disabled must also survive enabling it.
            initialized_again.set_noise_suppression_strength(0.61);
            initialized_again.apply_config(config());
            fresh = processor();
            fresh.set_noise_suppression_strength(0.61);
        }
        for frame_index in 0..100 {
            let input = stationary_noise(frame_index);
            let mut actual = [0; FRAME_SAMPLES];
            let mut expected = [0; FRAME_SAMPLES];
            initialized_again
                .process_capture_i16(&input, &mut actual)
                .unwrap();
            fresh.process_capture_i16(&input, &mut expected).unwrap();
            assert_eq!(actual, expected, "stage {stage}, frame {frame_index}");
        }
    }
}

pub fn noise_off_bypasses_capture_bit_exactly() {
    let mut capture =
        CaptureProcessing::new(Default::default(), CaptureEffects::default()).unwrap();
    // Include endpoints and a partial trailing frame, not just ordinary speech.
    let samples: Vec<i16> = (0..FRAME_SAMPLES * 2 + 17)
        .map(|index| match index % 5 {
            0 => i16::MIN,
            1 => i16::MAX,
            2 => -1,
            3 => 0,
            _ => 1,
        })
        .collect();
    for algorithm in [
        NoiseSuppressionAlgorithm::WebRtc,
        NoiseSuppressionAlgorithm::RnNoise,
        NoiseSuppressionAlgorithm::DeepFilterNet,
    ] {
        let enabled = CaptureEffects {
            noise_suppression: NoiseSuppression {
                enabled: true,
                algorithm,
                strength_percent: 100,
            },
            automatic_gain: false,
        };
        for frame_index in 0..3 {
            let mut active = stationary_noise(frame_index);
            capture.process(&mut active, 0, enabled).unwrap();
        }
        for strength_percent in [0, 100] {
            let mut output = samples.clone();
            capture
                .process(
                    &mut output,
                    0,
                    CaptureEffects {
                        noise_suppression: NoiseSuppression {
                            enabled: false,
                            strength_percent,
                            ..enabled.noise_suppression
                        },
                        automatic_gain: false,
                    },
                )
                .unwrap();
            assert_eq!(output, samples, "bypass changed {algorithm:?}");
        }
    }
}

/// Zero strength is the delayed dry path, so dragging the slider through zero
/// does not skip PCM or replay it. Only the checkbox removes the processing path.
pub fn neural_zero_strength_keeps_frame_alignment() {
    for algorithm in [
        NoiseSuppressionAlgorithm::RnNoise,
        NoiseSuppressionAlgorithm::DeepFilterNet,
    ] {
        for initially_zero in [true, false] {
            let initial = noise_effects(algorithm, if initially_zero { 0 } else { 100 });
            let mut capture = CaptureProcessing::new(Default::default(), initial).unwrap();
            let zero = noise_effects(algorithm, 0);
            let mut reference = CaptureProcessing::new(Default::default(), zero).unwrap();
            for frame_index in 0..160 {
                let effects = if frame_index < 100 {
                    initial
                } else {
                    noise_effects(algorithm, 0)
                };
                let mut output = stationary_noise(frame_index);
                let mut expected = output;
                capture.process(&mut output, 0, effects).unwrap();
                reference.process(&mut expected, 0, zero).unwrap();
                if frame_index >= 115 {
                    let error = output
                        .iter()
                        .zip(expected)
                        .map(|(&actual, expected)| (i32::from(actual) - i32::from(expected)).abs())
                        .max()
                        .unwrap();
                    assert!(
                        error <= 4,
                        "{algorithm:?} zero-strength PCM lost alignment: {error}, initially_zero={initially_zero}"
                    );
                }
            }
        }
    }
}

fn noise_effects(algorithm: NoiseSuppressionAlgorithm, strength_percent: u8) -> CaptureEffects {
    CaptureEffects {
        noise_suppression: NoiseSuppression {
            enabled: true,
            algorithm,
            strength_percent,
        },
        automatic_gain: false,
    }
}

/// Exercise the actual normalized-f32/i16 integration and live slider, not only
/// each adapter. Reuse prepared models; ignore the transition in the energy
/// window but require that every measured level changes stationary noise.
pub fn neural_capture_strength_is_monotonic_and_switches_live() {
    let mut capture =
        CaptureProcessing::new(Default::default(), CaptureEffects::default()).unwrap();
    for algorithm in [
        NoiseSuppressionAlgorithm::RnNoise,
        NoiseSuppressionAlgorithm::DeepFilterNet,
    ] {
        let mut energies = [0.0_f64; 4];
        for (strength_percent, energy) in [25, 50, 75, 100].into_iter().zip(&mut energies) {
            let effects = noise_effects(algorithm, strength_percent);
            for frame_index in 0..360 {
                let mut output = stationary_noise(frame_index);
                capture.process(&mut output, 0, effects).unwrap();
                if frame_index >= 240 {
                    *energy += output
                        .iter()
                        .map(|&sample| f64::from(sample).powi(2))
                        .sum::<f64>();
                }
            }
        }
        for adjacent in energies.windows(2) {
            assert!(
                adjacent[1] < adjacent[0] * 0.9,
                "{algorithm:?} strength must change actual capture: {energies:?}"
            );
        }
    }
}

/// A former full-suppression noise gate must not freeze an old dry spectrum.
/// Re-enable at partial strength with silent input: any audible output is stale
/// buffered audio, since the current stream supplies no sound at all.
pub fn neural_reactivation_and_history_clear_discard_buffered_audio() {
    let mut capture =
        CaptureProcessing::new(Default::default(), CaptureEffects::default()).unwrap();
    for algorithm in [
        NoiseSuppressionAlgorithm::RnNoise,
        NoiseSuppressionAlgorithm::DeepFilterNet,
    ] {
        for disable_before_resume in [true, false] {
            let full = noise_effects(algorithm, 100);
            for frame_index in 0..100 {
                let mut input = stationary_noise(frame_index);
                capture.process(&mut input, 0, full).unwrap();
            }
            if disable_before_resume {
                let off = CaptureEffects {
                    noise_suppression: NoiseSuppression {
                        enabled: false,
                        ..full.noise_suppression
                    },
                    ..full
                };
                capture.process(&mut [0; FRAME_SAMPLES], 0, off).unwrap();
            } else {
                // Simulates muting, capture queue loss or a new microphone epoch.
                capture.clear_history().unwrap();
            }
            let partial = noise_effects(algorithm, 25);
            let mut largest_residual = 0_i32;
            for _ in 0..8 {
                let mut silence = [0; FRAME_SAMPLES];
                capture.process(&mut silence, 0, partial).unwrap();
                largest_residual = largest_residual.max(
                    silence
                        .iter()
                        .map(|&sample| i32::from(sample).abs())
                        .max()
                        .unwrap(),
                );
            }
            assert!(
                largest_residual <= 3,
                "{algorithm:?} replayed buffered PCM (peak {largest_residual}, off={disable_before_resume})"
            );
        }
    }
}
