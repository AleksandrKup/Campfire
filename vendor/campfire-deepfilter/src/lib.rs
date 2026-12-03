//! Embedded, mono DeepFilterNet3. Construction belongs to the audio worker,
//! never to a device callback or the interface thread.

use anyhow::{ensure, Context, Result};
use campfire_libdf_runtime::tract::{DfParams, DfTract, RuntimeParams};
use ndarray::{ArrayView2, ArrayViewMut2};

pub const SAMPLE_RATE: usize = 48_000;
pub const FRAME_SAMPLES: usize = 480;
pub const LATENCY_SAMPLES: usize = 1_440;
pub const SOURCE_REVISION: &str = "7b14b895fe7fc42cab72b4a4c1e49c982bd6404b";
pub const MODEL_SHA256: &str = "c94d91f70911001c946e0fabb4aa9adc37045f45a03b56008cb0c8244cb63616";

// The only embedding site. The runtime has no default-model feature, duplicate
// model archive, model path or download fallback. Tar/ONNX parsing stays in RAM.
const MODEL: &[u8] = include_bytes!("../models/DeepFilterNet3_onnx.tar.gz");
const MAX_NOISY_MIX_STEP: f32 = 0.1; // Full slider travel takes ten 10 ms frames.

pub struct DeepFilterNet {
    runtime: DfTract,
    noisy_mix: f32,
    target_noisy_mix: f32,
    has_processed_frame: bool,
}

impl DeepFilterNet {
    /// Initializes a fresh model with full suppression and post-filter disabled.
    /// For an independent input stream create a new instance; upstream `init()`
    /// is not a full reset of recurrent state.
    pub fn new() -> Result<Self> {
        let parameters = DfParams::from_bytes(MODEL).context("Read embedded DeepFilterNet3")?;
        let runtime = DfTract::new(parameters, &RuntimeParams::default_with_ch(1))
            .context("Initialize DeepFilterNet3")?;
        ensure!(
            runtime.sr == SAMPLE_RATE
                && runtime.ch == 1
                && runtime.hop_size == FRAME_SAMPLES
                && runtime.fft_size == 960
                && runtime.lookahead == 2,
            "Unexpected embedded DeepFilterNet3 format"
        );
        Ok(Self {
            runtime,
            noisy_mix: 0.0,
            target_noisy_mix: 0.0,
            has_processed_frame: false,
        })
    }

    /// STFT/model alignment delay; excludes collecting a 10 ms frame, device
    /// buffers and inference time. The delay is unchanged at strength zero.
    pub const fn latency_samples(&self) -> usize {
        LATENCY_SAMPLES
    }

    /// Discards delayed PCM/STFT history when resuming after bypass or a gap.
    /// Keeps the prepared model, adaptation and current strength transition.
    /// This is not a full reset for a new independent input stream.
    pub fn clear_audio_history(&mut self) -> Result<()> {
        self.runtime
            .clear_audio_history()
            .context("Clear DeepFilterNet3 delayed audio")
    }

    /// Continuous strength 0..=1. Zero preserves the aligned input; one applies
    /// the complete model result. This changes neither latency nor model state.
    /// Complete zero-latency Off is a separate pipeline bypass, not this slider.
    pub fn set_strength(&mut self, strength: f32) -> Result<()> {
        ensure!(
            strength.is_finite() && (0.0..=1.0).contains(&strength),
            "DeepFilterNet strength must be finite and between 0 and 1"
        );
        self.set_target_mix(1.0 - strength);
        Ok(())
    }

    /// Limits attenuation with libDF's phase-aligned spectral blend. For 0 dB
    /// the original delayed spectrum is used; 100 dB denotes unlimited
    /// attenuation, as in the upstream API. Changes settle within 100 ms.
    pub fn set_attenuation_limit_db(&mut self, decibels: f32) -> Result<()> {
        ensure!(
            decibels.is_finite() && (0.0..=100.0).contains(&decibels),
            "DeepFilterNet attenuation limit must be finite and between 0 and 100 dB"
        );
        self.set_target_mix(if decibels >= 100.0 {
            0.0
        } else {
            10.0_f32.powf(-decibels / 20.0)
        });
        Ok(())
    }

    fn set_target_mix(&mut self, noisy_mix: f32) {
        self.target_noisy_mix = noisy_mix;
        // An initial setting has no previous audible output to crossfade.
        // Starting quietly must not first apply 100% suppression for 100 ms.
        if !self.has_processed_frame {
            self.noisy_mix = noisy_mix;
        }
    }

    /// Accepts one normalized mono f32 frame. Invalid values are rejected before
    /// touching recurrent state; on any error output is silence, never stale PCM.
    /// Inference may allocate internally and must run on the processing worker.
    pub fn process(
        &mut self,
        input: &[f32; FRAME_SAMPLES],
        output: &mut [f32; FRAME_SAMPLES],
    ) -> Result<()> {
        output.fill(0.0);
        ensure!(
            input
                .iter()
                .all(|sample| sample.is_finite() && sample.abs() <= 1.0),
            "DeepFilterNet expects finite normalized PCM in [-1, 1]"
        );
        self.has_processed_frame = true;
        self.noisy_mix = approach_mix(self.noisy_mix, self.target_noisy_mix);
        self.runtime.atten_lim = (self.noisy_mix > 0.0).then_some(self.noisy_mix);
        let input_view = ArrayView2::from_shape((1, FRAME_SAMPLES), input.as_slice())?;
        let output_view = ArrayViewMut2::from_shape((1, FRAME_SAMPLES), output.as_mut_slice())?;
        if let Err(error) = self.runtime.process(input_view, output_view) {
            output.fill(0.0);
            return Err(error.context("Process DeepFilterNet3 frame"));
        }
        if !output.iter().all(|sample| sample.is_finite()) {
            output.fill(0.0);
            anyhow::bail!("DeepFilterNet3 produced non-finite PCM");
        }
        Ok(())
    }
}

fn approach_mix(current: f32, target: f32) -> f32 {
    let remaining = target - current;
    if remaining.abs() <= MAX_NOISY_MIX_STEP {
        target
    } else {
        current + remaining.signum() * MAX_NOISY_MIX_STEP
    }
}

#[cfg(test)]
mod tests;
