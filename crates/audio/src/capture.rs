use super::{Audio, AudioPacketSender};
use crate::voice_codec::FRAME_SAMPLES as VOICE_SAMPLES_PER_PACKET;
use anyhow::{Result, ensure};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

mod worker;

#[cfg(feature = "test-support")]
pub(super) mod test_support;

pub(super) struct MicrophonePacketizer {
    resampler: super::voice_resampler::VoiceResampler,
    channels: usize,
    pending: Vec<i16>,
    sequence: u64,
    generation: u64,
    capturing: bool,
    controls: worker::CaptureControls,
    worker: worker::CaptureWorker,
    limiter: super::limiter::PeakLimiter,
}

impl MicrophonePacketizer {
    pub(super) fn new(
        audio: &Audio,
        muted: Arc<AtomicBool>,
        sender: impl AudioPacketSender,
        rate: u32,
        channels: usize,
    ) -> Result<Self> {
        ensure!(channels > 0, "У микрофона нет входных каналов");
        let controls = worker::CaptureControls {
            muted,
            deafened: audio.deafened.clone(),
            generation: audio.capture_generation.clone(),
            level: audio.level.clone(),
            input_gain: audio.input_gain.clone(),
            voice_activation: audio.voice_activation.clone(),
            speech_activity: audio.speech_activity.clone(),
            input_clipped: audio.input_clipped.clone(),
            capture_effects: audio.capture_effects.clone(),
            error: audio.capture_error.clone(),
        };
        let worker = worker::CaptureWorker::spawn(
            Box::new(sender),
            controls.clone(),
            audio.echo_reference.clone(),
            rand::random(),
            worker::TestHooks::default(),
        )?;
        Ok(Self::with_worker(rate, channels, controls, worker))
    }

    fn with_worker(
        rate: u32,
        channels: usize,
        controls: worker::CaptureControls,
        worker: worker::CaptureWorker,
    ) -> Self {
        Self {
            resampler: super::voice_resampler::VoiceResampler::new(rate),
            channels,
            pending: Vec::with_capacity(VOICE_SAMPLES_PER_PACKET),
            sequence: 0,
            capturing: false,
            generation: controls.generation.load(Ordering::Acquire),
            controls,
            worker,
            limiter: super::limiter::PeakLimiter::new(rate),
        }
    }

    pub(super) fn packetize_input<T: Copy>(
        &mut self,
        data: &[T],
        capture_delay_ms: i32,
        convert: impl Fn(T) -> f32,
    ) {
        let generation = self.controls.generation.load(Ordering::Acquire);
        let silent = self.controls.silent();
        // A staged microphone is already playing but still muted. It must not
        // clear the live device's meter while preferences are being saved.
        // On a real mute transition flush the packetizer exactly once.
        if silent && !self.capturing {
            return;
        }
        self.capturing = !silent;
        if self.generation != generation || silent {
            self.pending.clear();
            self.resampler.reset();
            self.limiter.reset();
            self.controls
                .speech_activity
                .store(false, Ordering::Relaxed);
            self.controls.level.store(0, Ordering::Relaxed);
            self.generation = generation;
            self.worker.discard_pending();
            if silent {
                return;
            }
        }
        let mut peak = 0.0f32;
        let gain = f32::from_bits(self.controls.input_gain.load(Ordering::Relaxed));
        for frame in data.chunks_exact(self.channels) {
            let mono = frame.iter().map(|&sample| convert(sample)).sum::<f32>()
                / self.channels as f32
                * gain;
            peak = peak.max(mono.abs());
            let mono = self.limiter.mono(mono);
            for mono in self.resampler.push(mono) {
                self.pending.push((mono.clamp(-1.0, 1.0) * 32767.0) as i16);
                if self.pending.len() == VOICE_SAMPLES_PER_PACKET {
                    let mut samples = [0; VOICE_SAMPLES_PER_PACKET];
                    samples.copy_from_slice(&self.pending);
                    self.pending.clear();
                    let sequence = self.sequence;
                    self.sequence = self.sequence.wrapping_add(1);
                    self.worker.enqueue(worker::CapturedPacket {
                        samples,
                        capture_sequence: sequence,
                        generation,
                        capture_delay_ms,
                        captured_at: std::time::Instant::now(),
                    });
                }
            }
        }
        self.controls.level.store(peak.to_bits(), Ordering::Relaxed);
        if peak >= 1.0 {
            self.controls.input_clipped.store(true, Ordering::Relaxed);
        }
    }
}

fn has_voice_level(samples: &[i16]) -> bool {
    // Use processed AC energy rather than raw microphone peaks or DC bias.
    let (sum, squared_sum) = samples
        .iter()
        .fold((0.0, 0.0), |(sum, squared_sum), &sample| {
            let sample = f64::from(sample) / 32768.0;
            (sum + sample, squared_sum + sample * sample)
        });
    let count = samples.len() as f64;
    squared_sum / count - (sum / count).powi(2) >= 0.012_f64.powi(2)
}
