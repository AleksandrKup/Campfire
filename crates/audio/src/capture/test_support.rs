//! Software fixtures for the capture packetizer.

use super::MicrophonePacketizer;
use crate::{
    capture_processing::CaptureProcessing,
    voice_activation::{ActivationGate, VoiceActivation},
    voice_codec::{
        self, FRAME_SAMPLES as VOICE_SAMPLES_PER_PACKET, SAMPLE_RATE as VOICE_SAMPLE_RATE,
    },
    voice_resampler::VoiceResampler,
};
use bytes::Bytes;
use campfire_application::voice::settings::CaptureEffects;
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering},
};
use tokio::sync::mpsc;

fn test_microphone(
    rate: u32,
    channels: usize,
    session: u64,
    queue_capacity: usize,
) -> (MicrophonePacketizer, mpsc::Receiver<Bytes>) {
    let (sender, receiver) = mpsc::channel(queue_capacity);
    let capture = MicrophonePacketizer {
        limiter: Default::default(),
        resampler: VoiceResampler::new(rate),
        channels,
        pending: vec![],
        sequence: 0,
        session,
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
    };
    (capture, receiver)
}

pub fn speech_indicator_ignores_background_peaks_and_reports_fresh_voice_frames() {
    let (mut capture, mut receiver) = test_microphone(VOICE_SAMPLE_RATE, 1, 123, 8);
    let quiet = [0.001; VOICE_SAMPLES_PER_PACKET];
    let mut background = quiet;
    background[VOICE_SAMPLES_PER_PACKET / 2] = 0.25;
    for _ in 0..3 {
        capture.packetize_input(&background, 0, |sample| sample);
        assert!(receiver.try_recv().is_ok());
        assert!(!capture.speech_activity.swap(false, Ordering::Relaxed));
    }
    let voiced = std::array::from_fn::<_, VOICE_SAMPLES_PER_PACKET, _>(|index| {
        (index as f32 * 0.06).sin() * 0.09
    });
    capture.packetize_input(&voiced, 0, |sample| sample);
    assert!(!capture.speech_activity.swap(false, Ordering::Relaxed));
    capture.packetize_input(&voiced, 0, |sample| sample);
    assert!(capture.speech_activity.swap(false, Ordering::Relaxed));
    capture.packetize_input(&quiet, 0, |sample| sample);
    assert!(!capture.speech_activity.swap(false, Ordering::Relaxed));
}

pub fn voice_activation_filters_packets_and_mute_clears_the_release_tail() {
    let (mut capture, mut receiver) = test_microphone(VOICE_SAMPLE_RATE, 1, 123, 8);
    let preferences = VoiceActivation {
        enabled: true,
        threshold_decibels: -20,
        release_milliseconds: 40,
    };
    capture
        .voice_activation
        .store(preferences.encode(), Ordering::Relaxed);
    capture.packetize_input(&[0.01; VOICE_SAMPLES_PER_PACKET], 0, |sample| sample);
    assert!(receiver.try_recv().is_err());
    assert!(!capture.speech_activity.load(Ordering::Relaxed));
    assert!(capture.level.load(Ordering::Relaxed) != 0);
    capture.packetize_input(&[0.5; VOICE_SAMPLES_PER_PACKET], 0, |sample| sample);
    let packet = receiver.try_recv().unwrap();
    assert_eq!(
        voice_codec::VoiceHeader::parse(&packet).unwrap().sequence,
        0
    );
    for expected_sequence in [1, 2] {
        capture.packetize_input(&[0.01; VOICE_SAMPLES_PER_PACKET], 0, |sample| sample);
        let packet = receiver.try_recv().unwrap();
        assert_eq!(
            voice_codec::VoiceHeader::parse(&packet).unwrap().sequence,
            expected_sequence
        );
    }
    capture.packetize_input(&[0.01; VOICE_SAMPLES_PER_PACKET], 0, |sample| sample);
    assert!(receiver.try_recv().is_err());
    capture.packetize_input(&[0.5; VOICE_SAMPLES_PER_PACKET], 0, |sample| sample);
    assert!(receiver.try_recv().is_ok());
    capture.packetize_input(&[0.5; VOICE_SAMPLES_PER_PACKET / 2], 0, |sample| sample);
    capture.muted.store(true, Ordering::Relaxed);
    capture.packetize_input(&[0.5; VOICE_SAMPLES_PER_PACKET], 0, |sample| sample);
    capture.muted.store(false, Ordering::Relaxed);
    capture.packetize_input(&[0.01; VOICE_SAMPLES_PER_PACKET], 0, |sample| sample);
    assert!(receiver.try_recv().is_err());
    assert!(!capture.speech_activity.load(Ordering::Relaxed));
    capture
        .voice_activation
        .store(VoiceActivation::default().encode(), Ordering::Relaxed);
    capture.packetize_input(&[0.01; VOICE_SAMPLES_PER_PACKET], 0, |sample| sample);
    assert!(voice_codec::VoiceHeader::parse(&receiver.try_recv().unwrap()).is_some());
}

pub fn capture_resampling_gain_clipping_and_mute_preserve_packet_format() {
    let (mut capture, mut receiver) = test_microphone(48_000, 2, 123, 8);
    let muted = capture.muted.clone();
    capture.packetize_input(&vec![0.5f32; 1920], 0, |sample| sample);
    let packet = receiver.try_recv().unwrap();
    let (header, payload) = voice_codec::parse_packet(&packet).unwrap();
    assert_eq!(header.sequence, 0);
    assert_eq!(
        opus_codec::packet_sample_count(&payload, voice_codec::CODEC_SAMPLE_RATE).unwrap(),
        VOICE_SAMPLES_PER_PACKET
    );
    assert_eq!(f32::from_bits(capture.level.load(Ordering::Relaxed)), 0.5);
    capture
        .input_gain
        .store(10.0f32.to_bits(), Ordering::Relaxed);
    capture.packetize_input(&vec![0.125; 1920], 0, |sample| sample);
    let packet = receiver.try_recv().unwrap();
    assert_eq!(
        voice_codec::VoiceHeader::parse(&packet).unwrap().sequence,
        1
    );
    assert!(capture.input_clipped.swap(false, Ordering::Relaxed));
    assert_eq!(f32::from_bits(capture.level.load(Ordering::Relaxed)), 1.25);
    capture
        .input_gain
        .store(0.0f32.to_bits(), Ordering::Relaxed);
    capture.packetize_input(&vec![0.75; 1920], 0, |sample| sample);
    let packet = receiver.try_recv().unwrap();
    assert_eq!(
        voice_codec::VoiceHeader::parse(&packet).unwrap().sequence,
        2
    );
    assert!(!capture.input_clipped.load(Ordering::Relaxed));
    assert_eq!(capture.level.load(Ordering::Relaxed), 0);
    muted.store(true, Ordering::Relaxed);
    capture.packetize_input(&vec![0.5; 1920], 0, |sample| sample);
    assert!(receiver.try_recv().is_err());
}

pub fn microphone_conversion_rejects_out_of_band_sound_before_opus() {
    for rate in [48_000u32, 44_100, 96_000] {
        let (mut capture, _) = test_microphone(rate, 1, 123, 8);
        let input: Vec<_> = (0..rate * 15 / 1000)
            .map(|index| {
                let phase = std::f64::consts::TAU * f64::from(index) / f64::from(rate);
                (0.2 * (phase * 12000.0).sin()
                    + if rate > VOICE_SAMPLE_RATE {
                        0.2 * (phase * 35000.0).sin()
                    } else {
                        0.0
                    }) as f32
            })
            .collect();
        for chunk in input.chunks(37) {
            capture.packetize_input(chunk, 0, |sample| sample);
        }
        // The first 20 ms Opus packet is still accumulating.
        let samples = &capture.pending[capture.pending.len() - VOICE_SAMPLES_PER_PACKET / 2..];
        let amplitude = |frequency: f64| {
            let (mut real, mut imag) = (0.0, 0.0);
            for (index, sample) in samples.iter().enumerate() {
                let phase =
                    std::f64::consts::TAU * frequency * index as f64 / f64::from(VOICE_SAMPLE_RATE);
                real += f64::from(*sample) * phase.cos();
                imag += f64::from(*sample) * phase.sin();
            }
            2.0 * real.hypot(imag) / (samples.len() as f64 * 32767.0)
        };
        let wanted = amplitude(12000.0);
        let alias = amplitude(13000.0);
        assert!(
            (0.13..0.21).contains(&wanted) && alias < 0.004,
            "{rate} Hz: wanted {wanted:.5}, alias {alias:.5}"
        );
    }
}

#[cfg(windows)]
pub fn probe_tone_packets() -> Vec<Bytes> {
    let (mut capture, mut receiver) = test_microphone(VOICE_SAMPLE_RATE, 1, rand::random(), 128);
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
