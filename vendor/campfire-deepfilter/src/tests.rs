use super::*;
use sha2::{Digest, Sha256};

#[test]
fn embedded_model_matches_pinned_upstream_archive() {
    assert_eq!(format!("{:x}", Sha256::digest(MODEL)), MODEL_SHA256);
}

#[test]
fn strength_transition_reaches_target_in_ten_frames() {
    for (start, target) in [(0.0, 1.0), (1.0, 0.0), (0.15, 0.81)] {
        let mut current = start;
        for _ in 0..10 {
            let next = approach_mix(current, target);
            assert!((next - current).abs() <= MAX_NOISY_MIX_STEP + f32::EPSILON);
            current = next;
        }
        assert_eq!(current, target);
    }
}

#[test]
fn invalid_input_and_settings_do_not_poison_model() -> Result<()> {
    let mut model = DeepFilterNet::new()?;
    for value in [f32::NAN, f32::INFINITY, -f32::INFINITY, 1.1] {
        let mut input = [0.0; FRAME_SAMPLES];
        input[31] = value;
        let mut output = [0.5; FRAME_SAMPLES];
        assert!(model.process(&input, &mut output).is_err());
        assert_eq!(output, [0.0; FRAME_SAMPLES]);
    }
    for strength in [f32::NAN, f32::INFINITY, -0.1, 1.1] {
        assert!(model.set_strength(strength).is_err());
    }
    for decibels in [f32::NAN, f32::INFINITY, -1.0, 101.0] {
        assert!(model.set_attenuation_limit_db(decibels).is_err());
    }
    model.process(&[0.0; FRAME_SAMPLES], &mut [0.0; FRAME_SAMPLES])?;
    Ok(())
}

#[test]
fn zero_strength_preserves_delayed_signal_from_startup() -> Result<()> {
    for level in [1.0, 0.0005] {
        check_aligned_zero_strength(level)?;
    }
    Ok(())
}

fn check_aligned_zero_strength(level: f32) -> Result<()> {
    let mut model = DeepFilterNet::new()?;
    model.set_strength(0.0)?;
    let input: Vec<f32> = (0..FRAME_SAMPLES * 40)
        .map(|index| {
            let time = index as f32 / SAMPLE_RATE as f32;
            level
                * (0.15 * (time * 701.0 * std::f32::consts::TAU).sin()
                    + 0.05 * (time * 1739.0 * std::f32::consts::TAU).sin())
        })
        .collect();
    let mut rendered = Vec::with_capacity(input.len());
    for frame in input.as_chunks::<FRAME_SAMPLES>().0 {
        let mut output = [0.0; FRAME_SAMPLES];
        model.process(frame, &mut output)?;
        rendered.extend_from_slice(&output);
    }
    let start = LATENCY_SAMPLES;
    assert!(rendered[..start]
        .iter()
        .all(|sample| sample.abs() < level * 0.0001));
    let worst_error = rendered[start..]
        .iter()
        .zip(&input[start - LATENCY_SAMPLES..input.len() - LATENCY_SAMPLES])
        .map(|(output, expected)| (output - expected).abs())
        .fold(0.0, f32::max);
    assert!(
        worst_error < level * 0.0001,
        "Aligned bypass error at level {level}: {worst_error}"
    );
    assert_eq!(model.latency_samples(), LATENCY_SAMPLES);
    Ok(())
}

#[test]
fn initial_strength_applies_immediately_and_later_changes_ramp() -> Result<()> {
    let mut model = DeepFilterNet::new()?;
    model.set_strength(0.25)?;
    assert_eq!(model.noisy_mix, 0.75);
    model.set_attenuation_limit_db(0.0)?;
    assert_eq!(model.noisy_mix, 1.0);
    assert_eq!(model.target_noisy_mix, 1.0);
    // Rejected PCM must not mark the stream as having started.
    assert!(model
        .process(&[f32::NAN; FRAME_SAMPLES], &mut [0.0; FRAME_SAMPLES])
        .is_err());
    assert!(!model.has_processed_frame);
    model.set_strength(0.5)?;
    assert_eq!(model.noisy_mix, 0.5);
    model.process(&[0.0; FRAME_SAMPLES], &mut [0.0; FRAME_SAMPLES])?;
    assert!(model.has_processed_frame);
    model.set_strength(0.0)?;
    assert_eq!(model.noisy_mix, 0.5);
    assert_eq!(model.target_noisy_mix, 1.0);
    model.process(&[0.0; FRAME_SAMPLES], &mut [0.0; FRAME_SAMPLES])?;
    assert!((model.noisy_mix - 0.6).abs() <= f32::EPSILON);
    Ok(())
}

#[test]
fn mutable_complex_views_write_back_to_the_exclusively_borrowed_storage() -> Result<()> {
    use campfire_libdf_runtime::{
        tract::{as_arrayview_mut_complex, as_slice_mut_complex, as_slice_mut_real},
        Complex32,
    };
    let mut samples = [1.0, 2.0, 3.0, 4.0];
    as_slice_mut_complex(&mut samples)[1].im = 7.0;
    assert_eq!(samples, [1.0, 2.0, 3.0, 7.0]);
    let mut complex = [Complex32::new(1.0, 2.0), Complex32::new(3.0, 4.0)];
    as_slice_mut_real(&mut complex)[2] = 9.0;
    assert_eq!(complex[1], Complex32::new(9.0, 4.0));
    let view = ndarray::ArrayViewMutD::from_shape(ndarray::IxDyn(&[1, 2, 2]), &mut samples)?;
    as_arrayview_mut_complex(view, &[1, 2])
        .as_slice_mut()
        .unwrap()[0]
        .re = -5.0;
    assert_eq!(samples, [-5.0, 2.0, 3.0, 7.0]);
    Ok(())
}

#[test]
fn strength_and_decibel_limit_use_the_same_spectral_coefficient() -> Result<()> {
    let mut model = DeepFilterNet::new()?;
    model.set_strength(0.5)?;
    assert_eq!(model.target_noisy_mix, 0.5);
    model.set_attenuation_limit_db(20.0 * 2.0_f32.log10())?;
    assert!((model.target_noisy_mix - 0.5).abs() < f32::EPSILON);
    model.set_attenuation_limit_db(0.0)?;
    assert_eq!(model.target_noisy_mix, 1.0);
    model.set_attenuation_limit_db(100.0)?;
    assert_eq!(model.target_noisy_mix, 0.0);
    Ok(())
}

#[test]
fn clearing_audio_history_discards_active_and_early_skipped_tail_without_reinitializing(
) -> Result<()> {
    for quiet_frames in [0, 8] {
        let mut model = DeepFilterNet::new()?;
        // Force the existing clean-speech route, so the exact delayed PCM is
        // observable rather than hidden by a model-generated suppression mask.
        model.runtime.min_db_thresh = -1000.0;
        model.runtime.max_db_erb_thresh = -1000.0;
        let mut output = [0.0; FRAME_SAMPLES];
        for frame in 0..16 {
            let input = std::array::from_fn(|sample| {
                let time = (frame * FRAME_SAMPLES + sample) as f32 / SAMPLE_RATE as f32;
                0.2 * (time * 701.0 * std::f32::consts::TAU).sin()
            });
            model.process(&input, &mut output)?;
        }
        for _ in 0..quiet_frames {
            model.process(&[0.0; FRAME_SAMPLES], &mut output)?;
        }
        if quiet_frames > 0 {
            assert_eq!(output, [0.0; FRAME_SAMPLES]);
            assert!(model.runtime.atten_lim.is_none());
        }
        let spectrum_address = model.runtime.spec_buf.as_slice::<f32>()?.as_ptr();
        let fft_plan = std::sync::Arc::clone(&model.runtime.df_states[0].fft_forward);
        model.clear_audio_history()?;
        assert_eq!(
            model.runtime.spec_buf.as_slice::<f32>()?.as_ptr(),
            spectrum_address
        );
        assert!(std::sync::Arc::ptr_eq(
            &fft_plan,
            &model.runtime.df_states[0].fft_forward
        ));
        assert_eq!(model.noisy_mix, 0.0);
        assert_eq!(model.target_noisy_mix, 0.0);
        assert!(model.has_processed_frame);

        // A finite blend makes all post-clear quiet frames advance. Clean
        // speech routing remains exact, independently of the blend coefficient.
        model.set_strength(0.5)?;
        let mut input = [0.0; FRAME_SAMPLES * 10];
        let pulse_sample = FRAME_SAMPLES + 23;
        input[pulse_sample] = 0.25;
        let mut rendered = Vec::with_capacity(input.len());
        for chunk in input.as_chunks::<FRAME_SAMPLES>().0 {
            model.process(chunk, &mut output)?;
            rendered.extend_from_slice(&output);
        }
        for (sample, actual) in rendered.into_iter().enumerate() {
            let expected = if sample == pulse_sample + LATENCY_SAMPLES {
                0.25
            } else {
                0.0
            };
            assert!(
                (actual - expected).abs() < 0.0001,
                "Stale/missing PCM after {quiet_frames} quiet frames at sample {sample}: {actual}"
            );
        }
    }
    Ok(())
}
