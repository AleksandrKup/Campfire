use super::echo::{EchoReference, FRAME_SAMPLES};
use crate::voice_codec::SAMPLE_RATE;
use anyhow::{Context, Result};
use campfire_application::voice::settings::{
    CaptureEffects, NoiseSuppression, NoiseSuppressionAlgorithm,
};
use sonora::{
    AudioProcessing, Config, StreamConfig,
    config::{
        AdaptiveDigital, EchoCanceller, EchoCanceller3Config, GainController2,
        NoiseSuppressionLevel,
    },
};
use std::sync::Arc;

#[cfg(feature = "test-support")]
pub mod strength_tests;
#[cfg(feature = "test-support")]
pub mod test_support;

const STREAM_FORMAT: StreamConfig = StreamConfig::new(SAMPLE_RATE, 1);
fn noise_config(preference: NoiseSuppression) -> Option<sonora::config::NoiseSuppression> {
    if !preference.is_active() || preference.algorithm != NoiseSuppressionAlgorithm::WebRtc {
        return None;
    }
    Some(sonora::config::NoiseSuppression {
        level: NoiseSuppressionLevel::High,
        ..Default::default()
    })
}

pub(super) struct CaptureProcessing {
    echo_reference: Arc<EchoReference>,
    processor: AudioProcessing,
    post_noise_gain: AudioProcessing,
    echo_generation: u64,
    echo_enabled: bool,
    effects: CaptureEffects,
    rnnoise: campfire_rnnoise::Denoiser,
    deepfilter: Box<campfire_deepfilter::DeepFilterNet>,
}

impl CaptureProcessing {
    // Construct on the capture processing worker before opening the input stream.
    // Tract's model state is thread-affine; it must never move into the callback.
    pub(super) fn new(echo_reference: Arc<EchoReference>, effects: CaptureEffects) -> Result<Self> {
        let mut echo_config = EchoCanceller3Config::default();
        // Detect local speech even when estimated echo power is higher.
        echo_config
            .suppressor
            .dominant_nearend_detection
            .enr_threshold = 2.0;
        let echo_enabled = echo_reference.enabled();
        let processor = AudioProcessing::builder()
            .echo_canceller3_config(echo_config)
            .config(capture_config(echo_enabled, effects))
            .capture_config(STREAM_FORMAT)
            .render_config(STREAM_FORMAT)
            .build();
        let mut processing = Self {
            echo_generation: echo_reference.generation(),
            echo_reference,
            processor,
            post_noise_gain: AudioProcessing::builder()
                .config(post_noise_gain_config(effects))
                .capture_config(STREAM_FORMAT)
                .render_config(STREAM_FORMAT)
                .build(),
            echo_enabled,
            effects,
            rnnoise: campfire_rnnoise::Denoiser::new().context("Не удалось подготовить RNNoise")?,
            deepfilter: Box::new(
                campfire_deepfilter::DeepFilterNet::new()
                    .context("Не удалось подготовить DeepFilterNet")?,
            ),
        };
        processing.set_strength(effects.noise_suppression)?;
        Ok(processing)
    }

    pub(super) fn process(
        &mut self,
        samples: &mut [i16],
        input_delay_ms: i32,
        effects: CaptureEffects,
    ) -> Result<()> {
        let mut effects = effects;
        effects.noise_suppression.normalize();
        let previous_noise = self.effects.noise_suppression;
        let noise = effects.noise_suppression;
        if noise.is_active()
            && (!previous_noise.is_active() || previous_noise.algorithm != noise.algorithm)
        {
            self.clear_neural_history()?;
        }
        let echo_enabled = self.echo_reference.enabled();
        let echo_generation = self.echo_reference.generation();
        let echo_changed = echo_enabled != self.echo_enabled;
        if echo_changed || effects != self.effects {
            self.processor
                .apply_config(capture_config(echo_enabled, effects));
            self.post_noise_gain
                .apply_config(post_noise_gain_config(effects));
            self.echo_enabled = echo_enabled;
            self.effects = effects;
        }
        self.set_strength(noise)?;
        if echo_enabled && !echo_changed && echo_generation != self.echo_generation {
            self.processor
                .initialize(STREAM_FORMAT, STREAM_FORMAT, STREAM_FORMAT, STREAM_FORMAT);
        }
        self.echo_generation = echo_generation;
        if !echo_enabled && !effects.automatic_gain && !noise.is_active() {
            return Ok(());
        }
        for frame in samples.as_chunks_mut::<FRAME_SAMPLES>().0 {
            if echo_enabled {
                self.process_echo_reference(input_delay_ms);
            }
            let use_sonora = echo_enabled
                || (effects.automatic_gain && !uses_neural_noise(effects))
                || (noise.is_active() && noise.algorithm == NoiseSuppressionAlgorithm::WebRtc);
            if use_sonora {
                let mut processed = [0; FRAME_SAMPLES];
                self.processor
                    .process_capture_i16(frame, &mut processed)
                    .map_err(|error| anyhow::anyhow!("Обработка микрофона: {error:?}"))?;
                frame.copy_from_slice(&processed);
            }
            if noise.is_active() && noise.algorithm != NoiseSuppressionAlgorithm::WebRtc {
                let mut normalized = frame.map(|sample| f32::from(sample) / 32768.0);
                match noise.algorithm {
                    NoiseSuppressionAlgorithm::RnNoise => {
                        self.rnnoise.process(&mut normalized);
                    }
                    NoiseSuppressionAlgorithm::DeepFilterNet => {
                        let mut output = [0.0; FRAME_SAMPLES];
                        self.deepfilter.process(&normalized, &mut output)?;
                        normalized = output;
                    }
                    NoiseSuppressionAlgorithm::WebRtc => unreachable!(),
                }
                for (destination, sample) in frame.iter_mut().zip(normalized) {
                    *destination = (sample * 32768.0).round().clamp(-32768.0, 32767.0) as i16;
                }
                if effects.automatic_gain {
                    let mut processed = [0; FRAME_SAMPLES];
                    self.post_noise_gain
                        .process_capture_i16(frame, &mut processed)
                        .map_err(|error| {
                            anyhow::anyhow!("Выравнивание громкости микрофона: {error:?}")
                        })?;
                    frame.copy_from_slice(&processed);
                }
            }
        }
        Ok(())
    }

    fn set_strength(&mut self, noise: NoiseSuppression) -> Result<()> {
        let strength = f32::from(noise.strength_percent.min(100)) / 100.0;
        self.rnnoise.set_strength(strength);
        self.deepfilter.set_strength(strength)?;
        // Preserve approximately the old 6/12/18 dB floor at 33/67/100%.
        let percent = strength * 100.0;
        let octaves = if percent <= 33.0 {
            percent / 33.0
        } else if percent <= 67.0 {
            1.0 + (percent - 33.0) / 34.0
        } else {
            2.0 + (percent - 67.0) / 33.0
        };
        self.processor
            .set_noise_suppression_strength((1.0 - 2.0_f32.powf(-octaves)) / 0.875);
        Ok(())
    }

    fn clear_neural_history(&mut self) -> Result<()> {
        for _ in 0..12 {
            let mut silence = [0.0; FRAME_SAMPLES];
            self.rnnoise.process(&mut silence);
        }
        self.deepfilter.clear_audio_history()
    }

    pub(super) fn clear_history(&mut self) -> Result<()> {
        self.processor
            .initialize(STREAM_FORMAT, STREAM_FORMAT, STREAM_FORMAT, STREAM_FORMAT);
        self.post_noise_gain
            .initialize(STREAM_FORMAT, STREAM_FORMAT, STREAM_FORMAT, STREAM_FORMAT);
        self.clear_neural_history()?;
        self.set_strength(self.effects.noise_suppression)
    }

    fn process_echo_reference(&mut self, input_delay_ms: i32) {
        let mut rendered = [0.0; FRAME_SAMPLES];
        let mut playback_delay_ms = 0;
        if let Some(reference) = self.echo_reference.next_frame() {
            rendered = reference.samples;
            playback_delay_ms = reference.playback_delay_ms;
        }
        let mut processed_render = [0.0; FRAME_SAMPLES];
        let _ = self
            .processor
            .process_render_f32(&[&rendered], &mut [&mut processed_render]);
        let _ = self
            .processor
            .set_stream_delay_ms(input_delay_ms + playback_delay_ms);
    }
}

fn capture_config(echo_enabled: bool, effects: CaptureEffects) -> Config {
    Config {
        echo_canceller: echo_enabled.then(EchoCanceller::default),
        noise_suppression: noise_config(effects.noise_suppression),
        gain_controller2: automatic_gain_config(
            effects.automatic_gain && !uses_neural_noise(effects),
        ),
        ..Config::default()
    }
}

fn uses_neural_noise(effects: CaptureEffects) -> bool {
    effects.noise_suppression.is_active()
        && effects.noise_suppression.algorithm != NoiseSuppressionAlgorithm::WebRtc
}

fn post_noise_gain_config(effects: CaptureEffects) -> Config {
    Config {
        gain_controller2: automatic_gain_config(
            effects.automatic_gain && uses_neural_noise(effects),
        ),
        ..Config::default()
    }
}

fn automatic_gain_config(enabled: bool) -> Option<GainController2> {
    enabled.then(|| GainController2 {
        adaptive_digital: Some(AdaptiveDigital {
            initial_gain_db: 0.0,
            max_gain_db: 12.0,
            ..Default::default()
        }),
        ..Default::default()
    })
}
