use super::*;
use crate::media::audio::echo::{EchoRender, Frame};
use rand::{Rng, SeedableRng, rngs::StdRng};

#[test]
fn noise_level_can_change_live_and_off_restores_unprocessed_capture() {
    let mut random = StdRng::seed_from_u64(62);
    let frames: Vec<[i16; FRAME_SAMPLES]> = (0..400)
        .map(|_| std::array::from_fn(|_| random.random_range(-2400..2400)))
        .collect();
    let mut capture = CaptureProcessing::new(Default::default(), NoiseSuppression::Off);
    let energies = [
        NoiseSuppression::Off,
        NoiseSuppression::Low,
        NoiseSuppression::Moderate,
        NoiseSuppression::High,
        NoiseSuppression::Off,
    ]
    .map(|level| {
        let mut output_energy = 0.0;
        for (index, &input) in frames.iter().enumerate() {
            let mut output = input;
            capture.process(&mut output, 0, level);
            if level == NoiseSuppression::Off {
                assert_eq!(output, input);
            }
            if index >= 300 {
                output_energy += output
                    .iter()
                    .map(|&sample| f64::from(sample).powi(2))
                    .sum::<f64>();
            }
        }
        output_energy
    });
    assert!(
        energies
            .windows(2)
            .take(3)
            .all(|pair| pair[1] < pair[0] * 0.6),
        "stationary noise energy by level: {energies:?}"
    );
}

#[test]
fn suppresses_a_delayed_copy_of_the_playback_signal() {
    let reference = Arc::new(EchoReference::default());
    let mut capture = CaptureProcessing::new(reference.clone(), NoiseSuppression::Off);
    reference.set_enabled(true);
    let mut render = EchoRender::new(reference, SAMPLE_RATE);
    let mut random = StdRng::seed_from_u64(41);
    let mut previous = [0.0; FRAME_SAMPLES];
    let (mut input_energy, mut output_energy) = (0.0, 0.0);
    for index in 0..450 {
        let samples: Frame = std::array::from_fn(|_| random.random_range(-0.45f32..0.45));
        assert!(render.active());
        for sample in samples {
            render.push(sample, 0);
        }
        let mut microphone = previous.map(|sample| (sample * 0.6 * 32767.0) as i16);
        if index >= 350 {
            input_energy += microphone
                .iter()
                .map(|&sample| f64::from(sample).powi(2))
                .sum::<f64>();
        }
        capture.process(&mut microphone, 10, NoiseSuppression::Off);
        if index >= 350 {
            output_energy += microphone
                .iter()
                .map(|&sample| f64::from(sample).powi(2))
                .sum::<f64>();
        }
        previous = samples;
    }
    assert!(
        output_energy < input_energy * 0.25,
        "echo energy ratio: {}",
        output_energy / input_energy
    );
}

#[test]
fn preserves_independent_speech_like_signal_during_double_talk() {
    const MEASUREMENT_START: usize = 300;
    let reference = Arc::new(EchoReference::default());
    reference.set_enabled(true);
    let mut render = EchoRender::new(reference.clone(), SAMPLE_RATE);
    let mut capture = CaptureProcessing::new(reference, NoiseSuppression::Off);
    let mut random = StdRng::seed_from_u64(92);
    let mut previous_render = [0.0; FRAME_SAMPLES];
    let mut microphone_voice = Vec::new();
    let mut microphone_echo = Vec::new();
    let mut processed_microphone = Vec::new();

    for frame_index in 0..400 {
        let playback: Frame = std::array::from_fn(|_| random.random_range(-0.45..0.45));
        assert!(render.active());
        for sample in playback {
            render.push(sample, 0);
        }
        let near_end: Frame = std::array::from_fn(|index| {
            if frame_index < 250 {
                return 0.0;
            }
            let seconds = (frame_index * FRAME_SAMPLES + index) as f32 / SAMPLE_RATE as f32;
            let envelope = (std::f32::consts::PI * (4.0 * seconds).fract())
                .sin()
                .powi(2);
            let phase = std::f32::consts::TAU * 157.0 * seconds + 12.0 * (8.0 * seconds).sin();
            envelope
                * (0.12 * phase.sin() + 0.08 * (3.0 * phase).sin() + 0.04 * (5.0 * phase).sin())
        });
        let echo = previous_render.map(|sample| sample * 0.6);
        let mut microphone: [i16; FRAME_SAMPLES] =
            std::array::from_fn(|index| ((near_end[index] + echo[index]) * 32767.0) as i16);
        capture.process(&mut microphone, 10, NoiseSuppression::Off);
        if frame_index >= MEASUREMENT_START {
            microphone_voice.extend(near_end);
            microphone_echo.extend(echo);
            processed_microphone.extend(microphone.map(|sample| f32::from(sample) / 32767.0));
        }
        previous_render = playback;
    }

    let voice_gain = matching_gain(&microphone_voice, &processed_microphone);
    let echo_gain = matching_gain(&microphone_echo, &processed_microphone);
    assert!(
        voice_gain >= 0.55,
        "retained near-end gain: {voice_gain:.3}"
    );
    assert!(echo_gain <= 0.3, "residual echo gain: {echo_gain:.3}");
}

fn matching_gain(original: &[f32], processed: &[f32]) -> f32 {
    // Allow for the filter's delay and measure each known source by correlation.
    (0..=2 * FRAME_SAMPLES)
        .map(|delay| {
            let processed = &processed[delay..];
            let original = &original[..processed.len()];
            let matching_signal: f32 = original
                .iter()
                .zip(processed)
                .step_by(4)
                .map(|(original, processed)| original * processed)
                .sum();
            let signal_energy: f32 = original
                .iter()
                .step_by(4)
                .map(|sample| sample * sample)
                .sum();
            (matching_signal / signal_energy).abs()
        })
        .fold(0.0f32, f32::max)
}
