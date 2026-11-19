use super::echo::{EchoReference, FRAME_SAMPLES};
use crate::media::voice_codec::SAMPLE_RATE;
use serde::{Deserialize, Serialize};
use sonora::{
    AudioProcessing, Config, StreamConfig,
    config::{EchoCanceller, EchoCanceller3Config, NoiseSuppressionLevel},
};
use std::sync::Arc;

#[cfg(test)]
mod tests;

const STREAM_FORMAT: StreamConfig = StreamConfig::new(SAMPLE_RATE, 1);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[repr(u8)]
#[serde(rename_all = "snake_case")]
pub(crate) enum NoiseSuppression {
    #[default]
    Off,
    Low,
    Moderate,
    High,
}

impl NoiseSuppression {
    pub(crate) fn decode(value: u8) -> Self {
        match value {
            value if value == Self::Low as u8 => Self::Low,
            value if value == Self::Moderate as u8 => Self::Moderate,
            value if value == Self::High as u8 => Self::High,
            _ => Self::Off,
        }
    }

    fn config(self) -> Option<sonora::config::NoiseSuppression> {
        let level = match self {
            Self::Off => return None,
            Self::Low => NoiseSuppressionLevel::Low,
            Self::Moderate => NoiseSuppressionLevel::Moderate,
            Self::High => NoiseSuppressionLevel::High,
        };
        Some(sonora::config::NoiseSuppression {
            level,
            ..Default::default()
        })
    }
}

pub(super) struct CaptureProcessing {
    echo_reference: Arc<EchoReference>,
    processor: AudioProcessing,
    echo_generation: u64,
    echo_enabled: bool,
    noise_suppression: NoiseSuppression,
}

impl CaptureProcessing {
    pub(super) fn new(
        echo_reference: Arc<EchoReference>,
        noise_suppression: NoiseSuppression,
    ) -> Self {
        let mut echo_config = EchoCanceller3Config::default();
        // Detect local speech even when estimated echo power is higher.
        echo_config
            .suppressor
            .dominant_nearend_detection
            .enr_threshold = 2.0;
        let echo_enabled = echo_reference.enabled();
        let processor = AudioProcessing::builder()
            .echo_canceller3_config(echo_config)
            .config(capture_config(echo_enabled, noise_suppression))
            .capture_config(STREAM_FORMAT)
            .render_config(STREAM_FORMAT)
            .build();
        Self {
            echo_generation: echo_reference.generation(),
            echo_reference,
            processor,
            echo_enabled,
            noise_suppression,
        }
    }

    pub(super) fn process(
        &mut self,
        samples: &mut [i16],
        input_delay_ms: i32,
        noise_suppression: NoiseSuppression,
    ) {
        let echo_enabled = self.echo_reference.enabled();
        let echo_generation = self.echo_reference.generation();
        let echo_changed = echo_enabled != self.echo_enabled;
        if echo_changed || noise_suppression != self.noise_suppression {
            self.processor
                .apply_config(capture_config(echo_enabled, noise_suppression));
            self.echo_enabled = echo_enabled;
            self.noise_suppression = noise_suppression;
        }
        if echo_enabled && !echo_changed && echo_generation != self.echo_generation {
            self.processor
                .initialize(STREAM_FORMAT, STREAM_FORMAT, STREAM_FORMAT, STREAM_FORMAT);
        }
        self.echo_generation = echo_generation;
        if !echo_enabled && noise_suppression == NoiseSuppression::Off {
            return;
        }
        for frame in samples.as_chunks_mut::<FRAME_SAMPLES>().0 {
            if echo_enabled {
                self.process_echo_reference(input_delay_ms);
            }
            let mut processed = [0; FRAME_SAMPLES];
            if self
                .processor
                .process_capture_i16(frame, &mut processed)
                .is_ok()
            {
                frame.copy_from_slice(&processed);
            }
        }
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

fn capture_config(echo_enabled: bool, noise_suppression: NoiseSuppression) -> Config {
    Config {
        echo_canceller: echo_enabled.then(EchoCanceller::default),
        noise_suppression: noise_suppression.config(),
        ..Config::default()
    }
}
