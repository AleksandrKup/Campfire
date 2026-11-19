use crate::media::voice_codec::SAMPLE_RATE;
use sonora::{AudioProcessing, Config, StreamConfig, config::EchoCanceller};
use std::{
    collections::VecDeque,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

const FRAME_SAMPLES: usize = SAMPLE_RATE as usize / 100;
const RENDER_QUEUE_SIZE: usize = 8;
const MAX_REFERENCE_AGE: Duration = Duration::from_millis(120);
const STREAM_FORMAT: StreamConfig = StreamConfig::new(SAMPLE_RATE, 1);
type Frame = [f32; FRAME_SAMPLES];

struct RenderFrame {
    samples: Frame,
    playback_delay_ms: i32,
    queued_at: Instant,
}

pub(super) struct EchoReference {
    enabled: AtomicBool,
    generation: AtomicU64,
    frames: Mutex<VecDeque<RenderFrame>>,
}

impl Default for EchoReference {
    fn default() -> Self {
        Self {
            enabled: AtomicBool::new(false),
            generation: AtomicU64::new(0),
            frames: Mutex::new(VecDeque::with_capacity(RENDER_QUEUE_SIZE)),
        }
    }
}

impl EchoReference {
    pub(super) fn set_enabled(&self, enabled: bool) {
        if self.enabled.swap(enabled, Ordering::Relaxed) != enabled {
            self.clear();
        }
    }

    pub(super) fn clear(&self) {
        let mut frames = self.frames.lock().unwrap();
        self.generation.fetch_add(1, Ordering::Release);
        frames.clear();
    }

    fn next_frame(&self) -> Option<RenderFrame> {
        let mut frames = self.frames.try_lock().ok()?;
        frames.retain(|frame| frame.queued_at.elapsed() <= MAX_REFERENCE_AGE);
        frames.pop_front()
    }
}

pub(super) struct EchoRender {
    reference: Arc<EchoReference>,
    output_rate: u32,
    phase: u32,
    samples: Frame,
    length: usize,
    generation: u64,
}

impl EchoRender {
    pub(super) fn new(reference: Arc<EchoReference>, output_rate: u32) -> Self {
        Self {
            reference,
            output_rate,
            phase: 0,
            samples: [0.0; FRAME_SAMPLES],
            length: 0,
            generation: 0,
        }
    }

    pub(super) fn active(&mut self) -> bool {
        let generation = self.reference.generation.load(Ordering::Acquire);
        if generation != self.generation {
            self.phase = 0;
            self.length = 0;
            self.generation = generation;
        }
        self.reference.enabled.load(Ordering::Relaxed)
    }

    pub(super) fn push(&mut self, sample: f32, playback_delay_ms: i32) {
        self.phase += SAMPLE_RATE;
        while self.phase >= self.output_rate {
            self.phase -= self.output_rate;
            self.samples[self.length] = sample;
            self.length += 1;
            if self.length == FRAME_SAMPLES {
                self.length = 0;
                if let Ok(mut frames) = self.reference.frames.try_lock() {
                    if self.generation != self.reference.generation.load(Ordering::Acquire) {
                        return;
                    }
                    if frames.len() == RENDER_QUEUE_SIZE {
                        frames.pop_front();
                    }
                    frames.push_back(RenderFrame {
                        samples: self.samples,
                        playback_delay_ms,
                        queued_at: Instant::now(),
                    });
                }
            }
        }
    }
}

pub(super) struct EchoCapture {
    reference: Arc<EchoReference>,
    processor: AudioProcessing,
    generation: u64,
}

impl EchoCapture {
    pub(super) fn new(reference: Arc<EchoReference>) -> Self {
        let processor = AudioProcessing::builder()
            .config(Config {
                echo_canceller: Some(EchoCanceller::default()),
                ..Config::default()
            })
            .capture_config(STREAM_FORMAT)
            .render_config(STREAM_FORMAT)
            .build();
        let generation = reference.generation.load(Ordering::Acquire);
        Self {
            reference,
            processor,
            generation,
        }
    }

    pub(super) fn process(&mut self, samples: &mut [i16], input_delay_ms: i32) {
        if !self.reference.enabled.load(Ordering::Relaxed) {
            return;
        }
        let generation = self.reference.generation.load(Ordering::Acquire);
        if generation != self.generation {
            self.processor
                .initialize(STREAM_FORMAT, STREAM_FORMAT, STREAM_FORMAT, STREAM_FORMAT);
            self.generation = generation;
        }
        for frame in samples.as_chunks_mut::<FRAME_SAMPLES>().0 {
            let mut rendered = [0.0; FRAME_SAMPLES];
            let mut playback_delay_ms = 0;
            if let Some(reference) = self.reference.next_frame() {
                rendered = reference.samples;
                playback_delay_ms = reference.playback_delay_ms;
            }
            let mut processed_render = [0.0; FRAME_SAMPLES];
            let mut processed_capture = [0; FRAME_SAMPLES];
            let _ = self
                .processor
                .process_render_f32(&[&rendered], &mut [&mut processed_render]);
            let _ = self
                .processor
                .set_stream_delay_ms(input_delay_ms + playback_delay_ms);
            if self
                .processor
                .process_capture_i16(frame, &mut processed_capture)
                .is_ok()
            {
                frame.copy_from_slice(&processed_capture);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::{Rng, SeedableRng, rngs::StdRng};

    #[test]
    fn suppresses_a_delayed_copy_of_the_playback_signal() {
        let reference = Arc::new(EchoReference::default());
        reference.set_enabled(true);
        let mut render = EchoRender::new(reference.clone(), SAMPLE_RATE);
        let mut capture = EchoCapture::new(reference);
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
            capture.process(&mut microphone, 10);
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
}
