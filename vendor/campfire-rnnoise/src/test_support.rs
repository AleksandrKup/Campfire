//! Regression scenarios called by Campfire's fixed-slot test runner.
use super::{Denoiser, FRAME_SAMPLES, InitializationError};
use std::ffi::c_void;

unsafe extern "C" {
    fn campfire_rnnoise_reference_process_frame(
        state: *mut c_void,
        output: *mut f32,
        input: *const f32,
    ) -> f32;
}

fn signal(frame_index: usize) -> [f32; FRAME_SAMPLES] {
    let mut random = (frame_index as u32).wrapping_mul(1_664_525).wrapping_add(1);
    std::array::from_fn(|sample_index| {
        random = random.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let noise = (random as f64 / u32::MAX as f64 * 2.0 - 1.0) as f32;
        let time = (frame_index * FRAME_SAMPLES + sample_index) as f32 / 48_000.0;
        // Alternating silence, speech-like harmonics and broadband noise also
        // exercise the upstream early-silence branch and gain memory.
        match (frame_index / 25) % 4 {
            0 => 0.06 * noise,
            1 => 0.08 * (time * 190.0 * std::f32::consts::TAU).sin() + 0.04 * noise,
            2 => 0.0,
            _ => 0.09 * (time * 310.0 * std::f32::consts::TAU).sin() + 0.08 * noise,
        }
    })
}

fn reference_process(denoiser: &mut Denoiser, frame: &mut [f32; FRAME_SAMPLES]) -> f32 {
    for sample in frame.iter_mut() {
        *sample = sample.clamp(-1.0, 1.0) * 32768.0;
    }
    let samples = frame.as_mut_ptr();
    let probability = unsafe {
        campfire_rnnoise_reference_process_frame(denoiser.state.as_ptr(), samples, samples)
    };
    for sample in frame.iter_mut() {
        *sample /= 32768.0;
    }
    probability
}

fn assert_same_frame(actual: &[f32; FRAME_SAMPLES], expected: &[f32; FRAME_SAMPLES]) {
    for (sample_index, (&actual, &expected)) in actual.iter().zip(expected).enumerate() {
        assert_eq!(
            actual.to_bits(),
            expected.to_bits(),
            "sample {sample_index}"
        );
    }
}

/// Full strength must retain the exact upstream arithmetic, not just sound similar.
pub fn full_strength_matches_upstream() -> Result<(), InitializationError> {
    let mut patched = Denoiser::new()?;
    let mut upstream = Denoiser::new()?;
    for frame_index in 0..200 {
        let mut actual = signal(frame_index);
        let mut expected = actual;
        let actual_vad = patched.process(&mut actual);
        let expected_vad = reference_process(&mut upstream, &mut expected);
        assert_same_frame(&actual, &expected);
        assert_eq!(actual_vad.to_bits(), expected_vad.to_bits());
    }
    Ok(())
}

/// A constant spectral blend equals a blend of equally delayed outputs. This
/// fails if the dry branch accidentally uses current input or a different window.
pub fn intermediate_strength_preserves_frame_alignment() -> Result<(), InitializationError> {
    let strengths = [0.0, 0.25, 0.5, 0.75, 1.0];
    let mut processors = strengths
        .iter()
        .map(|&strength| {
            let mut processor = Denoiser::new()?;
            processor.set_strength(strength);
            Ok(processor)
        })
        .collect::<Result<Vec<_>, InitializationError>>()?;
    let mut reduction_energy = 0.0_f64;
    for frame_index in 0..160 {
        let input = signal(frame_index);
        let mut outputs = [input; 5];
        for (processor, output) in processors.iter_mut().zip(&mut outputs) {
            processor.process(output);
        }
        for (sample_index, (&dry, &wet)) in outputs[0].iter().zip(&outputs[4]).enumerate() {
            reduction_energy += f64::from(dry - wet).powi(2);
            for (&strength, output) in strengths[1..4].iter().zip(&outputs[1..4]) {
                let expected = dry + strength * (wet - dry);
                let error = (output[sample_index] - expected).abs();
                assert!(
                    error < 0.000_02,
                    "alignment error {error}, frame {frame_index}"
                );
            }
        }
    }
    assert!(
        reduction_energy > 0.01,
        "the comparison signal must actually be denoised"
    );
    Ok(())
}

/// Slider changes must ramp without resetting inference or overlap-add history.
pub fn strength_ramps_and_preserves_model_state() -> Result<(), InitializationError> {
    let mut varied = Denoiser::new()?;
    let mut reference = Denoiser::new()?;
    let mut previous_strength = varied.applied_strength();
    for frame_index in 0..220 {
        if frame_index == 50 {
            varied.set_strength(0.0);
        } else if frame_index == 110 {
            varied.set_strength(0.37);
        } else if frame_index == 160 {
            varied.set_strength(1.0);
        }
        let mut actual = signal(frame_index);
        let mut expected = actual;
        let actual_vad = varied.process(&mut actual);
        let reference_vad = reference_process(&mut reference, &mut expected);
        let applied = varied.applied_strength();
        assert!((applied - previous_strength).abs() <= 0.100_001);
        assert!(actual.iter().all(|sample| sample.is_finite()));
        assert_eq!(
            actual_vad.to_bits(),
            reference_vad.to_bits(),
            "model state changed"
        );
        if frame_index == 61 {
            assert_eq!(applied, 0.0);
        } else if frame_index == 115 {
            assert_eq!(applied, 0.37);
        }
        // Once the ramp and previous synthesis window have elapsed, the output
        // also returns to bit-exact upstream: no stale dry frame or reinit.
        if frame_index >= 172 {
            assert_eq!(applied, 1.0);
            assert_same_frame(&actual, &expected);
        }
        previous_strength = applied;
    }
    Ok(())
}

pub fn invalid_input_is_bounded_and_state_is_send() -> Result<(), InitializationError> {
    fn assert_send<T: Send>() {}
    assert_send::<Denoiser>();
    let mut processor = Denoiser::new()?;
    processor.set_strength(f32::NAN);
    assert_eq!(processor.applied_strength(), 0.0);
    for frame_index in 0..20 {
        let mut frame = std::array::from_fn(|index| match (index + frame_index) % 6 {
            0 => f32::NAN,
            1 => f32::INFINITY,
            2 => f32::NEG_INFINITY,
            3 => f32::MAX,
            4 => -f32::MAX,
            _ => 0.1,
        });
        let probability = processor.process(&mut frame);
        assert!(probability.is_finite());
        assert!(
            frame
                .iter()
                .all(|sample| sample.is_finite() && sample.abs() < 4.0)
        );
    }
    processor.set_strength(2.0);
    for _ in 0..12 {
        processor.process(&mut [0.0; FRAME_SAMPLES]);
    }
    assert_eq!(processor.applied_strength(), 1.0);
    Ok(())
}
