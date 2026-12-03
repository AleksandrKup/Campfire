use super::*;
use crate::echo::{EchoRender, Frame};
use rand::{Rng, SeedableRng, rngs::StdRng};

pub fn noise_level_can_change_live_and_off_restores_unprocessed_capture() {
    let mut random = StdRng::seed_from_u64(62);
    let frames: Vec<[i16; FRAME_SAMPLES]> = (0..400)
        .map(|_| std::array::from_fn(|_| random.random_range(-2400..2400)))
        .collect();
    let mut capture =
        CaptureProcessing::new(Default::default(), CaptureEffects::default()).unwrap();
    let energies = [0, 33, 67, 100, 0].map(|strength_percent| {
        let level = NoiseSuppression {
            enabled: strength_percent > 0,
            strength_percent,
            ..Default::default()
        };
        let effects = CaptureEffects {
            noise_suppression: level,
            ..Default::default()
        };
        let mut output_energy = 0.0;
        for (index, &input) in frames.iter().enumerate() {
            let mut output = input;
            capture.process(&mut output, 0, effects).unwrap();
            if !level.is_active() {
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

pub fn automatic_gain_raises_quiet_input_and_can_be_disabled_live() {
    let off = CaptureEffects::default();
    let enabled = CaptureEffects {
        automatic_gain: true,
        ..off
    };
    let mut capture = CaptureProcessing::new(Default::default(), off).unwrap();
    let mut phase = 0.0;
    let mut input_energy = 0.0;
    let mut output_energy = 0.0;
    let mut last_input = [0; FRAME_SAMPLES];
    for frame_index in 0..400 {
        let input = std::array::from_fn(|sample_index| {
            let time = (frame_index * FRAME_SAMPLES + sample_index) as f32 / SAMPLE_RATE as f32;
            let pitch = 145.0 + 35.0 * (4.0 * time).sin();
            phase += std::f32::consts::TAU * pitch / SAMPLE_RATE as f32;
            let envelope = 0.15 + 0.85 * (1.0 - (std::f32::consts::TAU * 3.4 * time).cos()) * 0.5;
            let voiced = phase.sin() + 0.47 * (2.0 * phase).sin() + 0.38 * (3.0 * phase).sin();
            (0.018 * envelope * voiced * f32::from(i16::MAX)) as i16
        });
        let mut output = input;
        capture.process(&mut output, 0, enabled).unwrap();
        if frame_index >= 300 {
            input_energy += input
                .iter()
                .map(|&sample| f64::from(sample).powi(2))
                .sum::<f64>();
            output_energy += output
                .iter()
                .map(|&sample| f64::from(sample).powi(2))
                .sum::<f64>();
        }
        last_input = input;
    }
    let gain = (output_energy / input_energy).sqrt();
    assert!((1.2..=4.1).contains(&gain), "quiet-input gain: {gain:.3}");
    let mut bypassed = last_input;
    capture.process(&mut bypassed, 0, off).unwrap();
    assert_eq!(bypassed, last_input);
}

pub fn preserves_independent_speech_like_signal_during_double_talk() {
    const SPEECH_START: usize = 250;
    const MEASUREMENT_START: usize = 300;
    let reference = Arc::new(EchoReference::default());
    reference.set_enabled(true);
    let mut render = EchoRender::new(reference.clone(), SAMPLE_RATE);
    let mut capture = CaptureProcessing::new(reference, CaptureEffects::default()).unwrap();
    let mut random = StdRng::seed_from_u64(92);
    let mut previous_render = [0.0; FRAME_SAMPLES];
    let mut microphone_voice = Vec::new();
    let mut microphone_echo = Vec::new();
    let mut processed_microphone = Vec::new();
    let (mut echo_input_energy, mut echo_output_energy) = (0.0, 0.0);

    for frame_index in 0..400 {
        let playback: Frame = std::array::from_fn(|_| random.random_range(-0.45..0.45));
        assert!(render.active());
        for sample in playback {
            render.push(sample, 0);
        }
        let near_end: Frame = std::array::from_fn(|index| {
            if frame_index < SPEECH_START {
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
        capture
            .process(&mut microphone, 10, CaptureEffects::default())
            .unwrap();
        if (150..SPEECH_START).contains(&frame_index) {
            echo_input_energy += echo.iter().map(|sample| sample.powi(2)).sum::<f32>();
            echo_output_energy += microphone
                .iter()
                .map(|&sample| (f32::from(sample) / 32767.0).powi(2))
                .sum::<f32>();
        }
        if frame_index >= MEASUREMENT_START {
            microphone_voice.extend(near_end);
            microphone_echo.extend(echo);
            processed_microphone.extend(microphone.map(|sample| f32::from(sample) / 32767.0));
        }
        previous_render = playback;
    }

    let echo_energy_ratio = echo_output_energy / echo_input_energy;
    assert!(
        echo_energy_ratio < 0.25,
        "echo-only energy ratio: {echo_energy_ratio:.3}"
    );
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
