//! Fixed-slot regression scenarios for Campfire's continuous NS strength patch.
use crate::{
    config::{NS_FRAME_SIZE, NsConfig, SuppressionLevel},
    noise_suppressor::NoiseSuppressor,
};

fn noise(frame_index: usize) -> [f32; NS_FRAME_SIZE] {
    let mut random = (frame_index as u32).wrapping_mul(1_664_525).wrapping_add(1);
    std::array::from_fn(|_| {
        random = random.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (random as f64 / u32::MAX as f64 * 2.0 - 1.0) as f32 * 2_000.0
    })
}

fn suppressor() -> NoiseSuppressor {
    NoiseSuppressor::new_with_bands(
        NsConfig {
            target_level: SuppressionLevel::K18dB,
        },
        3,
    )
}

/// Uses the unmodified upstream process body, not another call to the patched
/// implementation. Checks low-band output and both delayed upper bands.
pub fn full_strength_matches_upstream() {
    let mut patched = suppressor();
    let mut upstream = suppressor();
    patched.set_strength(1.0);
    for frame_index in 0..300 {
        let input = noise(frame_index);
        let mut actual = input;
        let mut expected = input;
        patched.analyze(&input);
        upstream.analyze(&input);
        patched.process(&mut actual);
        upstream.process_upstream_reference(&mut expected);
        assert_eq!(actual.map(f32::to_bits), expected.map(f32::to_bits));
        assert_eq!(
            patched.upper_band_gain().to_bits(),
            upstream.upper_band_gain().to_bits()
        );
        for band_index in 0..2 {
            actual = input;
            expected = input;
            patched.process_upper_band(&mut actual, band_index, patched.upper_band_gain());
            upstream.process_upper_band(&mut expected, band_index, upstream.upper_band_gain());
            assert_eq!(actual.map(f32::to_bits), expected.map(f32::to_bits));
        }
    }
}

/// Equal analysis/synthesis alignment is observable as linear interpolation of
/// the fully dry and wet outputs, including overlap carried from a prior frame.
pub fn intermediate_strength_is_aligned_and_ramps_without_reset() {
    let strengths = [0.0, 0.25, 0.5, 0.75, 1.0];
    let mut processors = strengths.map(|strength| {
        let mut processor = suppressor();
        processor.set_strength(strength);
        processor
    });
    let mut reduction_energy = 0.0_f64;
    for frame_index in 0..250 {
        let input = noise(frame_index);
        let mut outputs = [input; 5];
        for (processor, output) in processors.iter_mut().zip(&mut outputs) {
            processor.analyze(&input);
            processor.process(output);
        }
        for sample_index in 0..NS_FRAME_SIZE {
            let dry = outputs[0][sample_index];
            let wet = outputs[4][sample_index];
            reduction_energy += f64::from(dry - wet).powi(2);
            for strength_index in 1..4 {
                let expected = dry + strengths[strength_index] * (wet - dry);
                let error = (outputs[strength_index][sample_index] - expected).abs();
                assert!(error < 0.003, "window alignment error {error}");
            }
        }
        for strength_index in 1..4 {
            let dry = processors[0].upper_band_gain();
            let wet = processors[4].upper_band_gain();
            let expected = dry + strengths[strength_index] * (wet - dry);
            assert!((processors[strength_index].upper_band_gain() - expected).abs() < 0.000_001);
        }
    }
    assert!(reduction_energy > 1_000.0, "test signal must be denoised");

    let mut varied = suppressor();
    let mut upstream = suppressor();
    let mut last_strength = 1.0;
    for frame_index in 0..250 {
        if frame_index == 80 {
            varied.set_strength(0.13);
        } else if frame_index == 170 {
            varied.set_strength(1.0);
        }
        let input = noise(frame_index);
        let mut actual = input;
        let mut expected = input;
        varied.analyze(&input);
        upstream.analyze(&input);
        varied.process(&mut actual);
        upstream.process_upstream_reference(&mut expected);
        let applied = varied.applied_strength();
        assert!((applied - last_strength).abs() <= 0.100_001);
        assert!(
            actual.iter().any(|sample| sample.abs() > 0.1),
            "unexpected warmup gap"
        );
        if frame_index == 91 {
            assert_eq!(applied, 0.13);
        }
        if frame_index >= 182 {
            assert_eq!(applied, 1.0);
            assert_eq!(actual.map(f32::to_bits), expected.map(f32::to_bits));
        }
        last_strength = applied;
    }
}
