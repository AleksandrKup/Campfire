use crate::media::voice_codec::SAMPLE_RATE;
use std::{
    collections::VecDeque,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

pub(super) const FRAME_SAMPLES: usize = SAMPLE_RATE as usize / 100;
const RENDER_QUEUE_SIZE: usize = 8;
const MAX_REFERENCE_AGE: Duration = Duration::from_millis(120);
pub(super) type Frame = [f32; FRAME_SAMPLES];

pub(super) struct RenderFrame {
    pub(super) samples: Frame,
    pub(super) playback_delay_ms: i32,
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

    pub(super) fn enabled(&self) -> bool {
        self.enabled.load(Ordering::Relaxed)
    }

    pub(super) fn generation(&self) -> u64 {
        self.generation.load(Ordering::Acquire)
    }

    pub(super) fn next_frame(&self) -> Option<RenderFrame> {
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
        let generation = self.reference.generation();
        if generation != self.generation {
            self.phase = 0;
            self.length = 0;
            self.generation = generation;
        }
        self.reference.enabled()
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
                    if self.generation != self.reference.generation() {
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
