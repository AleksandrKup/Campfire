use super::echo::{EchoReference, FRAME_SAMPLES};
use crate::voice_codec::SAMPLE_RATE;
use campfire_application::voice::settings::{CaptureEffects, NoiseSuppression};
use sonora::{
    AudioProcessing, Config, StreamConfig,
    config::{
        AdaptiveDigital, EchoCanceller, EchoCanceller3Config, GainController2,
        NoiseSuppressionLevel,
    },
};
use std::sync::Arc;

#[cfg(feature = "test-support")]
pub mod test_support;

const STREAM_FORMAT: StreamConfig = StreamConfig::new(SAMPLE_RATE, 1);
fn noise_config(preference: NoiseSuppression) -> Option<sonora::config::NoiseSuppression> {
    let level = match preference {
        NoiseSuppression::Off => return None,
        NoiseSuppression::Low => NoiseSuppressionLevel::Low,
        NoiseSuppression::Moderate => NoiseSuppressionLevel::Moderate,
        NoiseSuppression::High => NoiseSuppressionLevel::High,
    };
    Some(sonora::config::NoiseSuppression {
        level,
        ..Default::default()
    })
}

pub(super) struct CaptureProcessing {
    echo_reference: Arc<EchoReference>,
    processor: AudioProcessing,
    echo_generation: u64,
    echo_enabled: bool,
    effects: CaptureEffects,
}

impl CaptureProcessing {
    pub(super) fn new(echo_reference: Arc<EchoReference>, effects: CaptureEffects) -> Self {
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
        Self {
            echo_generation: echo_reference.generation(),
            echo_reference,
            processor,
            echo_enabled,
            effects,
        }
    }

    pub(super) fn process(
        &mut self,
        samples: &mut [i16],
        input_delay_ms: i32,
        effects: CaptureEffects,
    ) {
        let echo_enabled = self.echo_reference.enabled();
        let echo_generation = self.echo_reference.generation();
        let echo_changed = echo_enabled != self.echo_enabled;
        if echo_changed || effects != self.effects {
            self.processor
                .apply_config(capture_config(echo_enabled, effects));
            self.echo_enabled = echo_enabled;
            self.effects = effects;
        }
        if echo_enabled && !echo_changed && echo_generation != self.echo_generation {
            self.processor
                .initialize(STREAM_FORMAT, STREAM_FORMAT, STREAM_FORMAT, STREAM_FORMAT);
        }
        self.echo_generation = echo_generation;
        if !echo_enabled && effects == CaptureEffects::default() {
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

fn capture_config(echo_enabled: bool, effects: CaptureEffects) -> Config {
    Config {
        echo_canceller: echo_enabled.then(EchoCanceller::default),
        noise_suppression: noise_config(effects.noise_suppression),
        gain_controller2: effects.automatic_gain.then(|| GainController2 {
            adaptive_digital: Some(AdaptiveDigital {
                initial_gain_db: 0.0,
                max_gain_db: 12.0,
                ..Default::default()
            }),
            ..Default::default()
        }),
        ..Config::default()
    }
}
