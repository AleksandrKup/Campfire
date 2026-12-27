//! Software fixtures for the capture packetizer.

use super::{MicrophonePacketizer, worker};
use crate::{
    voice_activation::VoiceActivation,
    voice_codec::{
        self, FRAME_SAMPLES as VOICE_SAMPLES_PER_PACKET, SAMPLE_RATE as VOICE_SAMPLE_RATE,
    },
};
use bytes::Bytes;
use campfire_application::voice::settings::CaptureEffects;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
};
use tokio::sync::mpsc;

fn test_microphone(
    rate: u32,
    channels: usize,
    session: u64,
    queue_capacity: usize,
) -> (MicrophonePacketizer, mpsc::Receiver<Bytes>) {
    test_microphone_with_hooks(
        rate,
        channels,
        session,
        queue_capacity,
        worker::TestHooks::default(),
    )
}

fn test_microphone_with_hooks(
    rate: u32,
    channels: usize,
    session: u64,
    queue_capacity: usize,
    hooks: worker::TestHooks,
) -> (MicrophonePacketizer, mpsc::Receiver<Bytes>) {
    let (sender, receiver) = mpsc::channel(queue_capacity);
    let controls = worker::CaptureControls {
        muted: Arc::new(AtomicBool::new(false)),
        deafened: Arc::new(AtomicBool::new(false)),
        generation: Arc::new(AtomicU64::default()),
        level: Arc::new(AtomicU32::new(0)),
        input_gain: Arc::new(AtomicU32::new(1.0f32.to_bits())),
        voice_activation: Arc::new(AtomicU32::new(VoiceActivation::default().encode())),
        speech_activity: Arc::new(AtomicBool::new(false)),
        input_clipped: Arc::new(AtomicBool::new(false)),
        capture_effects: Arc::new(AtomicU32::new(CaptureEffects::default().encode())),
        error: Arc::new(Mutex::new(None)),
    };
    let worker = worker::CaptureWorker::spawn(
        Box::new(move |packet| sender.try_send(packet).is_ok()),
        controls.clone(),
        Default::default(),
        session,
        hooks,
    )
    .unwrap();
    let capture = MicrophonePacketizer::with_worker(rate, channels, controls, worker);
    (capture, receiver)
}

pub fn speech_indicator_ignores_background_peaks_and_reports_fresh_voice_frames() {
    // The muted candidate shares the old microphone's level until commit.
    // Isolate its callback from the worker to model a second device.
    let (mut staged, mut empty) = test_microphone(VOICE_SAMPLE_RATE, 1, 456, 8);
    staged.controls.muted = Arc::new(AtomicBool::new(true));
    staged
        .controls
        .speech_activity
        .store(true, Ordering::Relaxed);
    staged
        .controls
        .level
        .store(0.5f32.to_bits(), Ordering::Relaxed);
    for _ in 0..4 {
        staged.packetize_input(&[0.0; VOICE_SAMPLES_PER_PACKET], 0, |sample| sample);
    }
    assert!(staged.controls.speech_activity.load(Ordering::Relaxed));
    assert_eq!(
        staged.controls.level.load(Ordering::Relaxed),
        0.5f32.to_bits()
    );
    assert!(empty.try_recv().is_err());
    drop(staged);

    let (mut capture, mut receiver) = test_microphone(VOICE_SAMPLE_RATE, 1, 123, 8);
    let quiet = [0.001; VOICE_SAMPLES_PER_PACKET];
    let mut background = quiet;
    background[VOICE_SAMPLES_PER_PACKET / 2] = 0.25;
    for _ in 0..3 {
        capture.packetize_input(&background, 0, |sample| sample);
        capture.worker.wait_idle().unwrap();
        assert!(receiver.try_recv().is_ok());
        assert!(
            !capture
                .controls
                .speech_activity
                .swap(false, Ordering::Relaxed)
        );
    }
    let voiced = std::array::from_fn::<_, VOICE_SAMPLES_PER_PACKET, _>(|index| {
        (index as f32 * 0.06).sin() * 0.09
    });
    capture.packetize_input(&voiced, 0, |sample| sample);
    capture.worker.wait_idle().unwrap();
    assert!(
        !capture
            .controls
            .speech_activity
            .swap(false, Ordering::Relaxed)
    );
    capture.packetize_input(&voiced, 0, |sample| sample);
    capture.worker.wait_idle().unwrap();
    assert!(
        capture
            .controls
            .speech_activity
            .swap(false, Ordering::Relaxed)
    );
    capture.packetize_input(&quiet, 0, |sample| sample);
    capture.worker.wait_idle().unwrap();
    assert!(
        !capture
            .controls
            .speech_activity
            .swap(false, Ordering::Relaxed)
    );
}

pub fn voice_activation_filters_packets_and_mute_clears_the_release_tail() {
    let (mut capture, mut receiver) = test_microphone(VOICE_SAMPLE_RATE, 1, 123, 8);
    let preferences = VoiceActivation {
        enabled: true,
        threshold_decibels: -20,
        release_milliseconds: 40,
    };
    capture
        .controls
        .voice_activation
        .store(preferences.encode(), Ordering::Relaxed);
    capture.packetize_input(&[0.01; VOICE_SAMPLES_PER_PACKET], 0, |sample| sample);
    capture.worker.wait_idle().unwrap();
    assert!(receiver.try_recv().is_err());
    assert!(!capture.controls.speech_activity.load(Ordering::Relaxed));
    assert!(capture.controls.level.load(Ordering::Relaxed) != 0);
    capture.packetize_input(&[0.5; VOICE_SAMPLES_PER_PACKET], 0, |sample| sample);
    capture.worker.wait_idle().unwrap();
    let packet = receiver.try_recv().unwrap();
    assert_eq!(
        voice_codec::VoiceHeader::parse(&packet).unwrap().sequence,
        0
    );
    for expected_sequence in [1, 2] {
        capture.packetize_input(&[0.01; VOICE_SAMPLES_PER_PACKET], 0, |sample| sample);
        capture.worker.wait_idle().unwrap();
        let packet = receiver.try_recv().unwrap();
        assert_eq!(
            voice_codec::VoiceHeader::parse(&packet).unwrap().sequence,
            expected_sequence
        );
    }
    capture.packetize_input(&[0.01; VOICE_SAMPLES_PER_PACKET], 0, |sample| sample);
    capture.worker.wait_idle().unwrap();
    assert!(receiver.try_recv().is_err());
    capture.packetize_input(&[0.5; VOICE_SAMPLES_PER_PACKET], 0, |sample| sample);
    capture.worker.wait_idle().unwrap();
    assert!(receiver.try_recv().is_ok());
    capture.packetize_input(&[0.5; VOICE_SAMPLES_PER_PACKET / 2], 0, |sample| sample);
    capture.worker.wait_idle().unwrap();
    capture.controls.muted.store(true, Ordering::Relaxed);
    capture.controls.generation.fetch_add(1, Ordering::AcqRel);
    capture.packetize_input(&[0.5; VOICE_SAMPLES_PER_PACKET], 0, |sample| sample);
    capture.worker.wait_idle().unwrap();
    capture.controls.muted.store(false, Ordering::Relaxed);
    capture.controls.generation.fetch_add(1, Ordering::AcqRel);
    capture.packetize_input(&[0.01; VOICE_SAMPLES_PER_PACKET], 0, |sample| sample);
    capture.worker.wait_idle().unwrap();
    assert!(receiver.try_recv().is_err());
    assert!(!capture.controls.speech_activity.load(Ordering::Relaxed));
    capture
        .controls
        .voice_activation
        .store(VoiceActivation::default().encode(), Ordering::Relaxed);
    capture.packetize_input(&[0.01; VOICE_SAMPLES_PER_PACKET], 0, |sample| sample);
    capture.worker.wait_idle().unwrap();
    assert!(voice_codec::VoiceHeader::parse(&receiver.try_recv().unwrap()).is_some());
}

pub fn capture_resampling_gain_clipping_and_mute_preserve_packet_format() {
    let (mut capture, mut receiver) = test_microphone(48_000, 2, 123, 8);
    let muted = capture.controls.muted.clone();
    capture.packetize_input(&vec![0.5f32; 1920], 0, |sample| sample);
    capture.worker.wait_idle().unwrap();
    let packet = receiver.try_recv().unwrap();
    let (header, payload) = voice_codec::parse_packet(&packet).unwrap();
    assert_eq!(header.sequence, 0);
    assert_eq!(
        opus_codec::packet_sample_count(&payload, voice_codec::CODEC_SAMPLE_RATE).unwrap(),
        VOICE_SAMPLES_PER_PACKET
    );
    assert_eq!(
        f32::from_bits(capture.controls.level.load(Ordering::Relaxed)),
        0.5
    );
    capture
        .controls
        .input_gain
        .store(10.0f32.to_bits(), Ordering::Relaxed);
    capture.packetize_input(&vec![0.125; 1920], 0, |sample| sample);
    capture.worker.wait_idle().unwrap();
    let packet = receiver.try_recv().unwrap();
    assert_eq!(
        voice_codec::VoiceHeader::parse(&packet).unwrap().sequence,
        1
    );
    assert!(
        capture
            .controls
            .input_clipped
            .swap(false, Ordering::Relaxed)
    );
    assert_eq!(
        f32::from_bits(capture.controls.level.load(Ordering::Relaxed)),
        1.25
    );
    capture
        .controls
        .input_gain
        .store(0.0f32.to_bits(), Ordering::Relaxed);
    capture.packetize_input(&vec![0.75; 1920], 0, |sample| sample);
    capture.worker.wait_idle().unwrap();
    let packet = receiver.try_recv().unwrap();
    assert_eq!(
        voice_codec::VoiceHeader::parse(&packet).unwrap().sequence,
        2
    );
    assert!(!capture.controls.input_clipped.load(Ordering::Relaxed));
    assert_eq!(capture.controls.level.load(Ordering::Relaxed), 0);
    muted.store(true, Ordering::Relaxed);
    capture.controls.generation.fetch_add(1, Ordering::AcqRel);
    capture.packetize_input(&vec![0.5; 1920], 0, |sample| sample);
    capture.worker.wait_idle().unwrap();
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
            capture.worker.wait_idle().unwrap();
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
    for frame in samples.chunks(VOICE_SAMPLES_PER_PACKET) {
        capture.packetize_input(frame, 0, |sample| sample);
        capture.worker.wait_idle().unwrap();
    }
    let mut packets = Vec::new();
    while let Ok(packet) = receiver.try_recv() {
        packets.push(packet);
    }
    assert_eq!(packets.len(), 100);
    packets
}

pub fn slow_capture_processing_keeps_callback_nonblocking_and_queue_bounded() {
    let (started, observed) = crossbeam_channel::bounded(1);
    let (release, resume) = crossbeam_channel::bounded(1);
    let (mut capture, mut packets) = test_microphone_with_hooks(
        VOICE_SAMPLE_RATE,
        1,
        123,
        32,
        worker::TestHooks {
            pause_first_packet: Some((started, resume)),
        },
    );
    let input = [0.1; VOICE_SAMPLES_PER_PACKET];
    capture.packetize_input(&input, 0, |sample| sample);
    observed
        .recv_timeout(std::time::Duration::from_secs(10))
        .unwrap();
    // The consumer remains explicitly blocked. These callbacks must all return
    // before it is released; no scheduler-sensitive millisecond assertion.
    for _ in 0..64 {
        capture.packetize_input(&input, 0, |sample| sample);
    }
    assert_eq!(capture.worker.queued_packets(), worker::QUEUE_PACKETS);
    assert!(packets.try_recv().is_err());
    release
        .send(())
        .expect("The worker must still be waiting for explicit release");
    capture.worker.wait_idle().unwrap();
    let mut sequences = Vec::new();
    while let Ok(packet) = packets.try_recv() {
        sequences.push(voice_codec::VoiceHeader::parse(&packet).unwrap().sequence);
    }
    assert!(sequences.len() <= worker::QUEUE_PACKETS + 1);
    assert_eq!(capture.worker.queued_packets(), 0);
    // A heavily scheduled test machine may legitimately expire paused PCM.
    // A fresh frame still accounts for every overwritten/expired capture frame.
    capture.packetize_input(&input, 0, |sample| sample);
    capture.worker.wait_idle().unwrap();
    let fresh = packets.try_recv().unwrap();
    assert_eq!(
        voice_codec::VoiceHeader::parse(&fresh).unwrap().sequence,
        65
    );
    assert!(capture.controls.error.lock().unwrap().is_none());
}

pub fn capture_worker_rejects_audio_across_a_fast_mute_transition() {
    for deafen in [false, true] {
        let (started, observed) = crossbeam_channel::bounded(1);
        let (release, resume) = crossbeam_channel::bounded(1);
        let (mut capture, mut packets) = test_microphone_with_hooks(
            VOICE_SAMPLE_RATE,
            1,
            123,
            8,
            worker::TestHooks {
                pause_first_packet: Some((started, resume)),
            },
        );
        capture.packetize_input(&[0.5; VOICE_SAMPLES_PER_PACKET], 0, |sample| sample);
        observed
            .recv_timeout(std::time::Duration::from_secs(10))
            .unwrap();
        let flag = if deafen {
            &capture.controls.deafened
        } else {
            &capture.controls.muted
        };
        flag.store(true, Ordering::Release);
        capture.controls.generation.fetch_add(1, Ordering::AcqRel);
        flag.store(false, Ordering::Release);
        capture.controls.generation.fetch_add(1, Ordering::AcqRel);
        release.send(()).unwrap();
        capture.worker.wait_idle().unwrap();
        assert!(
            packets.try_recv().is_err(),
            "Stale pre-mute frame must be discarded"
        );
        capture.packetize_input(&[0.1; VOICE_SAMPLES_PER_PACKET], 0, |sample| sample);
        capture.worker.wait_idle().unwrap();
        let packet = packets
            .try_recv()
            .expect("Fresh unmuted frame should be transmitted");
        assert_eq!(
            voice_codec::VoiceHeader::parse(&packet).unwrap().sequence,
            0
        );
        assert!(
            packets.try_recv().is_err(),
            "Pre-mute PCM must not leave the worker"
        );
        assert!(capture.controls.error.lock().unwrap().is_none());
    }
}

pub fn capture_queue_overflow_signals_a_fresh_opus_session() {
    let (started, observed) = crossbeam_channel::bounded(1);
    let (release, resume) = crossbeam_channel::bounded(1);
    let (mut capture, mut packets) = test_microphone_with_hooks(
        VOICE_SAMPLE_RATE,
        1,
        123,
        16,
        worker::TestHooks {
            pause_first_packet: Some((started, resume)),
        },
    );
    let tone = std::array::from_fn::<_, VOICE_SAMPLES_PER_PACKET, _>(|index| {
        (index as f32 * std::f32::consts::TAU * 997.0 / VOICE_SAMPLE_RATE as f32).sin() * 0.3
    });
    capture.packetize_input(&tone, 0, |sample| sample);
    observed
        .recv_timeout(std::time::Duration::from_secs(10))
        .unwrap();
    let silence = [0.0; VOICE_SAMPLES_PER_PACKET];
    for _ in 0..5 {
        capture.packetize_input(&silence, 0, |sample| sample);
    }
    // Packet zero is held by the worker; packet one was overwritten in the
    // actual bounded PCM queue. The receiver could conceal it with PLC.
    assert_eq!(capture.worker.queued_packets(), worker::QUEUE_PACKETS);
    release.send(()).unwrap();
    capture.worker.wait_idle().unwrap();

    // A heavily scheduled machine may expire the paused batch. Fresh packets
    // still have to announce the reset and retain that session afterward.
    for _ in 0..2 {
        capture.packetize_input(&silence, 0, |sample| sample);
        capture.worker.wait_idle().unwrap();
    }
    let mut silence_headers = Vec::new();
    while let Ok(packet) = packets.try_recv() {
        let header = voice_codec::VoiceHeader::parse(&packet).unwrap();
        assert_ne!(header.sequence, 1, "Overwritten PCM must not be sent");
        if header.sequence >= 2 {
            assert_ne!(header.session, 123, "Capture gaps must reset the decoder");
            silence_headers.push(header);
        }
    }
    assert!(silence_headers.len() >= 2);
    assert_eq!(silence_headers[silence_headers.len() - 2].sequence, 6);
    assert_eq!(silence_headers.last().unwrap().sequence, 7);
    for pair in silence_headers.windows(2) {
        if pair[1].sequence == pair[0].sequence + 1 {
            assert_eq!(pair[1].session, pair[0].session);
        }
    }
    assert!(capture.controls.error.lock().unwrap().is_none());
}

pub fn dropping_capture_does_not_wait_for_busy_processing() {
    let (started, observed) = crossbeam_channel::bounded(1);
    let (release, resume) = crossbeam_channel::bounded(1);
    let (mut capture, mut packets) = test_microphone_with_hooks(
        VOICE_SAMPLE_RATE,
        1,
        123,
        8,
        worker::TestHooks {
            pause_first_packet: Some((started, resume)),
        },
    );
    capture.packetize_input(&[0.1; VOICE_SAMPLES_PER_PACKET], 0, |sample| sample);
    observed
        .recv_timeout(std::time::Duration::from_secs(10))
        .unwrap();
    drop(capture);
    // If Drop joined the processing thread, this release could never arrive
    // before the fixture's deadlock guard expired.
    release
        .send(())
        .expect("Dropping capture must not join its blocked worker");
    assert!(packets.blocking_recv().is_none());
}

pub fn resumed_capture_does_not_replay_pre_mute_opus_history() {
    let (mut capture, mut packets) = test_microphone(VOICE_SAMPLE_RATE, 1, 123, 8);
    let tone = std::array::from_fn::<_, VOICE_SAMPLES_PER_PACKET, _>(|index| {
        (index as f32 * std::f32::consts::TAU * 997.0 / VOICE_SAMPLE_RATE as f32).sin() * 0.3
    });
    let mut decoder = voice_codec::VoiceDecoder::new().unwrap();
    let mut session = 123;
    for _ in 0..8 {
        capture.packetize_input(&tone, 0, |sample| sample);
        capture.worker.wait_idle().unwrap();
        let packet = packets.try_recv().unwrap();
        let (header, payload) = voice_codec::parse_packet(&packet).unwrap();
        session = header.session;
        let _ = decoder.decode(header.sequence, Some(&payload));
    }
    capture.controls.muted.store(true, Ordering::Release);
    capture.controls.generation.fetch_add(1, Ordering::AcqRel);
    capture.packetize_input(&tone, 0, |sample| sample);
    capture.controls.muted.store(false, Ordering::Release);
    capture.controls.generation.fetch_add(1, Ordering::AcqRel);
    capture.packetize_input(&[0.0; VOICE_SAMPLES_PER_PACKET], 0, |sample| sample);
    capture.worker.wait_idle().unwrap();
    let packet = packets.try_recv().unwrap();
    let (header, payload) = voice_codec::parse_packet(&packet).unwrap();
    assert_ne!(
        header.session, session,
        "Resume must signal a fresh Opus decoder state"
    );
    assert_eq!(header.sequence, 0);
    if header.session != session {
        decoder = voice_codec::VoiceDecoder::new().unwrap();
    }
    let resumed = decoder.decode(header.sequence, Some(&payload));
    let rms = (resumed
        .iter()
        .map(|sample| f64::from(*sample).powi(2))
        .sum::<f64>()
        / resumed.len() as f64)
        .sqrt();
    assert!(
        rms < 0.003,
        "Pre-mute Opus history leaked into silent resumed audio: RMS {rms}"
    );
}
