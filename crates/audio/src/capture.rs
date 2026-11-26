use super::{Audio, AudioPacketSender, CaptureEffects, capture_processing::CaptureProcessing};
#[cfg(all(feature = "test-support", windows))]
use crate::voice_codec::SAMPLE_RATE as VOICE_SAMPLE_RATE;
use crate::{
    voice_activation::{ActivationGate, VoiceActivation},
    voice_codec::{self, FRAME_SAMPLES as VOICE_SAMPLES_PER_PACKET},
};
use anyhow::{Context, Result};
#[cfg(all(feature = "test-support", windows))]
use bytes::Bytes;
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering},
};
#[cfg(all(feature = "test-support", windows))]
use tokio::sync::mpsc;

pub(super) struct MicrophonePacketizer {
    pub(super) resampler: super::voice_resampler::VoiceResampler,
    pub(super) channels: usize,
    pub(super) pending: Vec<i16>,
    pub(super) sequence: u64,
    pub(super) session: u64,
    pub(super) encoder: voice_codec::VoiceEncoder,
    pub(super) sender: Box<dyn AudioPacketSender>,
    pub(super) muted: Arc<AtomicBool>,
    pub(super) deafened: Arc<AtomicBool>,
    pub(super) level: Arc<AtomicU32>,
    pub(super) input_gain: Arc<AtomicU32>,
    pub(super) voice_activation: Arc<AtomicU32>,
    pub(super) activation_gate: ActivationGate,
    pub(super) consecutive_active_frames: u8,
    pub(super) speech_activity: Arc<AtomicBool>,
    pub(super) input_clipped: Arc<AtomicBool>,
    pub(super) capture_effects: Arc<AtomicU8>,
    pub(super) processing: CaptureProcessing,
    pub(super) limiter: super::limiter::PeakLimiter,
}
impl MicrophonePacketizer {
    pub(super) fn new(
        audio: &Audio,
        sender: impl AudioPacketSender,
        rate: u32,
        channels: usize,
    ) -> Result<Self> {
        Ok(Self {
            resampler: super::voice_resampler::VoiceResampler::new(rate),
            channels,
            pending: Vec::with_capacity(VOICE_SAMPLES_PER_PACKET),
            sequence: 0,
            session: rand::random(),
            encoder: voice_codec::VoiceEncoder::new()
                .context("Не удалось запустить кодировщик Opus")?,
            sender: Box::new(sender),
            muted: audio.muted.clone(),
            deafened: audio.deafened.clone(),
            level: audio.level.clone(),
            input_gain: audio.input_gain.clone(),
            voice_activation: audio.voice_activation.clone(),
            activation_gate: ActivationGate::default(),
            consecutive_active_frames: 0,
            speech_activity: audio.speech_activity.clone(),
            input_clipped: audio.input_clipped.clone(),
            capture_effects: audio.capture_effects.clone(),
            processing: CaptureProcessing::new(
                audio.echo_reference.clone(),
                CaptureEffects::decode(audio.capture_effects.load(Ordering::Relaxed)),
            ),
            limiter: super::limiter::PeakLimiter::new(rate),
        })
    }
    pub(super) fn packetize_input<T: Copy>(
        &mut self,
        data: &[T],
        capture_delay_ms: i32,
        convert: impl Fn(T) -> f32,
    ) {
        if self.muted.load(Ordering::Relaxed) || self.deafened.load(Ordering::Relaxed) {
            self.pending.clear();
            self.resampler.reset();
            self.limiter.reset();
            self.activation_gate.reset();
            self.consecutive_active_frames = 0;
            self.speech_activity.store(false, Ordering::Relaxed);
            self.level.store(0, Ordering::Relaxed);
            return;
        }
        let mut peak = 0.0f32;
        let gain = f32::from_bits(self.input_gain.load(Ordering::Relaxed));
        let activation = VoiceActivation::decode(self.voice_activation.load(Ordering::Relaxed));
        for frame in data.chunks_exact(self.channels) {
            let mono = frame.iter().map(|&sample| convert(sample)).sum::<f32>()
                / self.channels as f32
                * gain;
            peak = peak.max(mono.abs());
            let mono = self.limiter.mono(mono);
            for mono in self.resampler.push(mono) {
                self.pending.push((mono.clamp(-1.0, 1.0) * 32767.0) as i16);
                if self.pending.len() == VOICE_SAMPLES_PER_PACKET {
                    self.processing.process(
                        &mut self.pending,
                        capture_delay_ms,
                        CaptureEffects::decode(self.capture_effects.load(Ordering::Relaxed)),
                    );
                    let allowed = self
                        .activation_gate
                        .permits_packet(&self.pending, activation);
                    if allowed && has_voice_level(&self.pending) {
                        self.consecutive_active_frames =
                            self.consecutive_active_frames.saturating_add(1);
                        if self.consecutive_active_frames >= 2 {
                            self.speech_activity.store(true, Ordering::Relaxed);
                        }
                    } else {
                        self.consecutive_active_frames = 0;
                    }
                    if !allowed {
                        self.pending.clear();
                        continue;
                    }
                    let header = voice_codec::VoiceHeader {
                        session: self.session,
                        sequence: self.sequence,
                    };
                    #[cfg(feature = "test-support")]
                    crate::trace_voice(header, "captured");
                    let packet = self.encoder.encode(header, &self.pending);
                    self.pending.clear();
                    self.sequence += 1;
                    #[cfg(feature = "test-support")]
                    if packet.is_err() {
                        crate::trace_voice(header, "encode_error");
                    }
                    if let Ok(packet) = packet {
                        let _ = self.sender.try_send_packet(packet);
                    }
                }
            }
        }
        self.level.store(peak.to_bits(), Ordering::Relaxed);
        if peak >= 1.0 {
            self.input_clipped.store(true, Ordering::Relaxed);
        }
    }
}
fn has_voice_level(samples: &[i16]) -> bool {
    // Measure the processed packet and remove DC bias. A raw microphone
    // peak, such as a single keyboard click, should not indicate speech.
    let (sum, squared_sum) = samples
        .iter()
        .fold((0.0, 0.0), |(sum, squared_sum), &sample| {
            let sample = f64::from(sample) / 32768.0;
            (sum + sample, squared_sum + sample * sample)
        });
    let count = samples.len() as f64;
    squared_sum / count - (sum / count).powi(2) >= 0.012_f64.powi(2)
}

#[cfg(all(feature = "test-support", windows))]
pub fn probe_tone_packets() -> Vec<Bytes> {
    let (sender, mut receiver) = mpsc::channel(128);
    let mut capture = MicrophonePacketizer {
        resampler: super::voice_resampler::VoiceResampler::new(VOICE_SAMPLE_RATE),
        channels: 1,
        pending: Vec::new(),
        sequence: 0,
        session: rand::random(),
        encoder: voice_codec::VoiceEncoder::new().unwrap(),
        sender: Box::new(move |packet| sender.try_send(packet).is_ok()),
        muted: Arc::new(AtomicBool::new(false)),
        deafened: Arc::new(AtomicBool::new(false)),
        level: Arc::new(AtomicU32::new(0)),
        input_gain: Arc::new(AtomicU32::new(1.0f32.to_bits())),
        voice_activation: Arc::new(AtomicU32::new(VoiceActivation::default().encode())),
        activation_gate: ActivationGate::default(),
        consecutive_active_frames: 0,
        speech_activity: Arc::new(AtomicBool::new(false)),
        input_clipped: Arc::new(AtomicBool::new(false)),
        capture_effects: Arc::new(AtomicU8::default()),
        processing: CaptureProcessing::new(Default::default(), CaptureEffects::default()),
        limiter: Default::default(),
    };
    let samples: Vec<f32> = (0..VOICE_SAMPLE_RATE * 2)
        .map(|sample_index| {
            (std::f32::consts::TAU * 997.0 * sample_index as f32 / VOICE_SAMPLE_RATE as f32).sin()
                * 0.05
        })
        .collect();
    capture.packetize_input(&samples, 0, |sample| sample);
    let mut packets = Vec::new();
    while let Ok(packet) = receiver.try_recv() {
        packets.push(packet);
    }
    assert_eq!(packets.len(), 100);
    packets
}
