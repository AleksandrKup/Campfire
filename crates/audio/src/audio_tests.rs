use super::{
    Audio,
    capture::MicrophonePacketizer,
    capture_processing::CaptureProcessing,
    playback::{Mixer, OutputMixer, PlaybackChannel, VoicePlayback, set_notification_gains},
    voice_activation::ActivationGate,
    voice_codec::{
        self, FRAME_SAMPLES as VOICE_SAMPLES_PER_PACKET, SAMPLE_RATE as VOICE_SAMPLE_RATE,
    },
    voice_output::VoiceOutputRate,
};
use anyhow::{Context, Result};
use bytes::Bytes;
use campfire_application::voice::settings::{CaptureEffects, VoiceActivation};
use cpal::traits::{DeviceTrait, HostTrait};
use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering},
    },
};
use tokio::sync::mpsc;

pub fn changing_voice_channels_clears_old_voice_but_keeps_screen_audio_notifications_and_volume() {
    let mut channels = HashMap::from([
        (
            "friend".into(),
            PlaybackChannel {
                gain: 2.0,
                samples: [[0.5; 2]].into(),
                session: Some(42),
                phase: 0.8,
                ..Default::default()
            },
        ),
        (
            "screen:friend".into(),
            PlaybackChannel {
                gain: 0.4,
                samples: [[1.0; 2]].into(),
                session: Some(3),
                ..Default::default()
            },
        ),
        (
            "__activity".into(),
            PlaybackChannel {
                samples: [[0.01; 2]].into(),
                ..Default::default()
            },
        ),
    ]);
    super::playback::reset_voice_channels(&mut channels);
    assert!(channels["friend"].samples.is_empty());
    assert_eq!(channels["friend"].session, None);
    assert_eq!(channels["friend"].phase, 0.0);
    assert_eq!(channels["friend"].gain, 2.0);
    assert_eq!(channels["screen:friend"].samples.front(), Some(&[1.0; 2]));
    assert_eq!(channels["screen:friend"].session, Some(3));
    assert_eq!(channels["screen:friend"].gain, 0.4);
    assert_eq!(channels["__activity"].samples.front(), Some(&[0.01; 2]));
}
pub fn notification_mute_preserves_voice_and_screen_output() {
    let channels = [
        ("voice", 0.2),
        ("screen:friend", 0.1),
        ("__ring", 0.3),
        ("__activity", 0.3),
    ]
    .map(|(key, value)| {
        (
            key.to_owned(),
            PlaybackChannel {
                samples: std::iter::repeat_n([value; 2], 64).collect(),
                gain: if key == "voice" { 2.0 } else { 1.0 },
                ..Default::default()
            },
        )
    });
    let mixer: Mixer = Arc::new(Mutex::new(HashMap::from(channels)));
    set_notification_gains(&mut mixer.lock().unwrap(), 0);
    let mut playback = OutputMixer {
        limiter: Default::default(),
        enabled: Arc::new(AtomicBool::new(true)),
        mixer: mixer.clone(),
        control: Default::default(),
        voice_inbox: Default::default(),
        pending_voice_batch: Default::default(),
        pending_screen_batch: Default::default(),
        deafened: Arc::new(AtomicBool::new(false)),
        output_rate: VoiceOutputRate::new(VOICE_SAMPLE_RATE),
        channels: 2,
        echo_render: None,
    };
    let mut output = [0.0; 16];
    playback.render_output(&mut output, 0, |sample| sample);
    assert!(output.iter().all(|sample| (*sample - 0.5).abs() < 1e-6));
    set_notification_gains(&mut mixer.lock().unwrap(), 200);
    let channels = mixer.lock().unwrap();
    assert_eq!(channels["voice"].gain, 2.0);
    assert_eq!(channels["screen:friend"].gain, 1.0);
    assert_eq!(channels["__ring"].gain, 1.0);
}
pub fn output_mixer_drains_voice_buffer_in_order_and_mute_clears_it() {
    let mut buffer = crate::voice_buffer::VoiceBuffer::default();
    let mut encoder = voice_codec::VoiceEncoder::new().unwrap();
    let mut reference_decoder = voice_codec::VoiceDecoder::new().unwrap();
    let start = std::time::Instant::now() - std::time::Duration::from_secs(1);
    let packets = [0u64, 1].map(|sequence| {
        let input = std::array::from_fn::<_, VOICE_SAMPLES_PER_PACKET, _>(|index| {
            (16_000.0 * (index as f32 * (0.2 + sequence as f32 * 0.1)).sin()) as i16
        });
        let packet = encoder
            .encode(
                voice_codec::VoiceHeader {
                    session: 1,
                    sequence,
                },
                &input,
            )
            .unwrap();
        voice_codec::parse_packet(&packet).unwrap().1
    });
    buffer.insert(1, packets[1].clone(), start);
    buffer.insert(
        0,
        packets[0].clone(),
        start + std::time::Duration::from_millis(20),
    );
    let mixer: Mixer = Arc::new(Mutex::new(HashMap::from([(
        "friend".into(),
        PlaybackChannel {
            voice_playback: Some(VoicePlayback {
                buffer,
                decoder: voice_codec::VoiceDecoder::new().unwrap(),
                history: Default::default(),
            }),
            ..Default::default()
        },
    )])));
    let mut playback = OutputMixer {
        limiter: Default::default(),
        enabled: Arc::new(AtomicBool::new(true)),
        mixer: mixer.clone(),
        control: Default::default(),
        voice_inbox: Default::default(),
        pending_voice_batch: Default::default(),
        pending_screen_batch: Default::default(),
        deafened: Arc::new(AtomicBool::new(false)),
        output_rate: VoiceOutputRate::new(VOICE_SAMPLE_RATE),
        channels: 2,
        echo_render: None,
    };
    let mut output = vec![0.0; VOICE_SAMPLES_PER_PACKET * 2];
    // A suspended output must not consume the queue shared with its replacement.
    playback.enabled.store(false, Ordering::Relaxed);
    playback.render_output(&mut output, 0, |sample| sample);
    assert!(output.iter().all(|sample| *sample == 0.0));
    playback.enabled.store(true, Ordering::Relaxed);
    for (sequence, packet) in packets.iter().enumerate() {
        let expected = reference_decoder.decode(sequence as u64, Some(packet));
        playback.render_output(&mut output, 0, |sample| sample);
        for (frame, sample) in output.as_chunks::<2>().0.iter().zip(expected) {
            assert_eq!(*frame, [sample.clamp(-1.0, 1.0); 2]);
        }
    }
    mixer
        .lock()
        .unwrap()
        .get_mut("friend")
        .unwrap()
        .set_gain(0.0);
    playback.render_output(&mut output, 0, |sample| sample);
    assert!(output.iter().all(|sample| *sample == 0.0));
    assert!(mixer.lock().unwrap()["friend"].voice_playback.is_none());
}

pub fn a_device_switch_rejects_late_packets_from_retired_voice_sessions() {
    let mut playback = PlaybackChannel::default();
    assert!(playback.accepts_session(9));
    assert!(playback.accepts_session(3));
    assert!(!playback.accepts_session(9));
    assert!(playback.accepts_session(3));
    assert_eq!(playback.session, Some(3));
}

fn screen_audio_datagram(session: u64, sequence: u64, sample: i16) -> bytes::Bytes {
    let mut packet = Vec::with_capacity(980);
    packet.extend_from_slice(b"CFA2");
    packet.extend_from_slice(&session.to_be_bytes());
    packet.extend_from_slice(&sequence.to_be_bytes());
    for _ in 0..super::screen_audio::FRAME_SAMPLES {
        packet.extend_from_slice(&sample.to_le_bytes());
        packet.extend_from_slice(&(-sample).to_le_bytes());
    }
    packet.into()
}

pub fn screen_audio_resumes_from_a_short_contiguous_run_after_a_gap() {
    use super::screen_audio::{ScreenAudioBuffer, ScreenAudioInput};
    let input = ScreenAudioInput::new(Arc::new(AtomicBool::new(false)));
    let mut buffer = ScreenAudioBuffer::default();
    let mut batch = std::collections::VecDeque::new();
    let mut samples = std::collections::VecDeque::new();
    for sequence in (0..8).chain(12..16) {
        input.submit(screen_audio_datagram(1, sequence, 16_384));
    }
    input.take(&mut batch);
    for packet in batch.drain(..) {
        buffer.insert(packet);
    }
    for _ in 0..11 {
        buffer.fill(&mut samples);
        assert!(!samples.is_empty());
        samples.clear();
    }
    buffer.fill(&mut samples);
    assert_eq!(samples.back(), Some(&[0.5, -0.5]));
}
pub fn screen_audio_masks_short_loss_and_reorders_packets_without_interface_polling() {
    use super::{playback::ScreenPlayback, screen_audio};

    let deafened = Arc::new(AtomicBool::new(false));
    let input = Arc::new(screen_audio::ScreenAudioInput::new(deafened.clone()));
    let mixer = Arc::new(Mutex::new(HashMap::from([(
        "screen:friend".into(),
        PlaybackChannel {
            rate: screen_audio::SAMPLE_RATE,
            screen_playback: Some(ScreenPlayback {
                input: input.clone(),
                buffer: Default::default(),
            }),
            ..Default::default()
        },
    )])));
    let mut output = OutputMixer {
        limiter: Default::default(),
        enabled: Arc::new(AtomicBool::new(true)),
        mixer: mixer.clone(),
        control: Default::default(),
        voice_inbox: Default::default(),
        pending_voice_batch: Default::default(),
        pending_screen_batch: Default::default(),
        deafened,
        output_rate: VoiceOutputRate::new(screen_audio::SAMPLE_RATE),
        channels: 2,
        echo_render: None,
    };
    let mut frame = [0.0; screen_audio::FRAME_SAMPLES * 2];
    let old_sample = 8192;
    let new_sample = 16_384;
    for sequence in 0..7 {
        input.submit(screen_audio_datagram(1, sequence, new_sample));
    }
    output.render_output(&mut frame, 0, |sample| sample);
    assert_eq!(frame, [0.0; screen_audio::FRAME_SAMPLES * 2]);
    input.submit(screen_audio_datagram(1, 7, new_sample));
    for played in 0..32 {
        let incoming = played + 8;
        if played == 4 {
            for sequence in [11, 9, 8, 10, 8] {
                input.submit(screen_audio_datagram(1, sequence, new_sample));
            }
        }
        if !matches!(incoming, 8..=11 | 16 | 17) {
            input.submit(screen_audio_datagram(1, incoming, new_sample));
        }
        output.render_output(&mut frame, 0, |sample| sample);
        assert!(
            frame
                .as_chunks::<2>()
                .0
                .iter()
                .all(|[left, right]| { *left > 0.16 && *right < -0.16 }),
            "audible gap in frame {played}"
        );
        if played < 16 {
            assert_eq!(frame[0], 0.5, "unexpected gap or duplicate before loss");
        }
    }

    for sequence in 0..8 {
        input.submit(screen_audio_datagram(2, sequence, old_sample));
    }
    input.submit(screen_audio_datagram(1, 60, new_sample));
    output.render_output(&mut frame, 0, |sample| sample);
    assert_eq!(frame[0], 0.25);
    assert_eq!(mixer.lock().unwrap()["screen:friend"].session, Some(2));

    let change_gain = |gain| {
        mixer
            .lock()
            .unwrap()
            .get_mut("screen:friend")
            .unwrap()
            .set_gain(gain)
    };
    change_gain(0.0);
    for sequence in 8..16 {
        input.submit(screen_audio_datagram(2, sequence, new_sample));
    }
    change_gain(0.5);
    output.render_output(&mut frame, 0, |sample| sample);
    assert_eq!(frame[0], 0.0);
    for sequence in 16..24 {
        input.submit(screen_audio_datagram(2, sequence, new_sample));
    }
    output.render_output(&mut frame, 0, |sample| sample);
    assert_eq!(frame[0], 0.25);

    // After a long stall only the latest 120 ms may be played.
    for sequence in 24..80 {
        input.submit(screen_audio_datagram(
            2,
            sequence,
            if sequence < 56 {
                old_sample
            } else {
                new_sample
            },
        ));
    }
    output.render_output(&mut frame, 0, |sample| sample);
    assert_eq!(frame[0], 0.25);
}
pub fn live_devices_switch_and_invalid_choices_preserve_working_streams() -> Result<()> {
    anyhow::ensure!(
        std::env::var("CAMPFIRE_TEST_MICROPHONE").as_deref() == Ok("1"),
        "Set CAMPFIRE_TEST_MICROPHONE=1 to explicitly enable microphone capture"
    );
    let host = cpal::default_host();
    let input_id = host
        .default_input_device()
        .context("No input")?
        .id()?
        .to_string();
    let output_id = host
        .default_output_device()
        .context("No output")?
        .id()?
        .to_string();
    let mut audio = Audio::open("")?;
    let original_mixer = audio.mixer.clone();
    audio.mixer.lock().unwrap().insert(
        "friend".into(),
        PlaybackChannel {
            gain: 1.75,
            ..Default::default()
        },
    );
    audio.input_gain.store(1.5f32.to_bits(), Ordering::Relaxed);
    audio.deafened.store(true, Ordering::Relaxed);
    audio.change_output(&output_id)?;
    assert_eq!(audio.output_device_id(), output_id);
    assert!(audio.change_output("invalid-device-id").is_err());
    assert_eq!(audio.output_device_id(), output_id);
    assert!(audio.output.enabled.load(Ordering::Relaxed));
    audio.change_output("")?;
    assert!(Arc::ptr_eq(&audio.mixer, &original_mixer));
    assert_eq!(audio.mixer.lock().unwrap()["friend"].gain, 1.75);
    assert!(audio.deafened.load(Ordering::Relaxed));
    assert!(audio.muted.load(Ordering::Relaxed));
    audio.deafened.store(false, Ordering::Relaxed);

    let (sender, mut receiver) = mpsc::channel(64);
    let packet_sender = || {
        let sender = sender.clone();
        move |packet| sender.try_send(packet).is_ok()
    };
    audio.microphone(packet_sender(), "", true)?;
    assert!(audio.muted.load(Ordering::Relaxed));
    audio.muted.store(false, Ordering::Relaxed);
    let receive_session = |receiver: &mut mpsc::Receiver<Bytes>| -> Result<u64> {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        loop {
            if let Ok(packet) = receiver.try_recv() {
                let (header, payload) =
                    voice_codec::parse_packet(&packet).context("Expected an Opus voice packet")?;
                assert_eq!(
                    opus_codec::packet_sample_count(&payload, voice_codec::CODEC_SAMPLE_RATE)?,
                    VOICE_SAMPLES_PER_PACKET
                );
                return Ok(header.session);
            }
            anyhow::ensure!(std::time::Instant::now() < deadline, "Capture stalled");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    };
    let original_session = receive_session(&mut receiver)?;
    audio.microphone(packet_sender(), &input_id, true)?;
    assert!(!audio.muted.load(Ordering::Relaxed));
    while receiver.try_recv().is_ok() {}
    let replacement_session = receive_session(&mut receiver)?;
    assert_ne!(replacement_session, original_session);
    assert!(
        audio
            .microphone(packet_sender(), "invalid-device-id", true)
            .is_err()
    );
    assert_eq!(audio.input_device_id(), Some(input_id.as_str()));
    assert!(!audio.muted.load(Ordering::Relaxed));
    while receiver.try_recv().is_ok() {}
    assert_eq!(receive_session(&mut receiver)?, replacement_session);
    audio.microphone(packet_sender(), "", true)?;
    assert_eq!(audio.input_device_id(), Some(""));
    assert_eq!(
        f32::from_bits(audio.input_gain.load(Ordering::Relaxed)),
        1.5
    );
    audio.muted.store(true, Ordering::Relaxed);
    audio.microphone(move |packet| sender.try_send(packet).is_ok(), "", false)?;
    assert!(audio.input_device_id().is_none());
    Ok(())
}

pub fn friends_can_be_amplified_independently_and_muted_immediately() {
    let mixer: Mixer = Arc::new(Mutex::new(HashMap::new()));
    for (peer, gain) in [("alice", 2.0), ("bob", 0.5)] {
        let mut channel = PlaybackChannel {
            samples: std::iter::repeat_n([0.125; 2], 320).collect(),
            ..Default::default()
        };
        channel.set_gain(gain);
        mixer.lock().unwrap().insert(peer.into(), channel);
    }
    let mut output = OutputMixer {
        limiter: Default::default(),
        enabled: Arc::new(AtomicBool::new(true)),
        mixer: mixer.clone(),
        control: Default::default(),
        voice_inbox: Default::default(),
        pending_voice_batch: Default::default(),
        pending_screen_batch: Default::default(),
        deafened: Arc::new(AtomicBool::new(false)),
        output_rate: VoiceOutputRate::new(VOICE_SAMPLE_RATE),
        channels: 2,
        echo_render: None,
    };
    let mut frame = [0.0; 2];
    output.render_output(&mut frame, 0, |sample| sample);
    assert_eq!(frame, [0.3125; 2]);
    mixer
        .lock()
        .unwrap()
        .get_mut("alice")
        .unwrap()
        .set_gain(0.0);
    output.render_output(&mut frame, 0, |sample| sample);
    assert_eq!(frame, [0.0625; 2]);
    assert_eq!(mixer.lock().unwrap()["bob"].gain, 0.5);
}
pub fn speech_indicator_ignores_background_peaks_and_reports_fresh_voice_frames() {
    let (mut capture, mut receiver) = test_microphone(VOICE_SAMPLE_RATE, 1);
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
    let (mut capture, mut receiver) = test_microphone(VOICE_SAMPLE_RATE, 1);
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
    let (mut capture, mut receiver) = test_microphone(48_000, 2);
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
pub fn stream_volume_is_independent_of_voice() {
    let mixer: Mixer = Arc::new(Mutex::new(HashMap::new()));
    for (key, gain, rate) in [
        ("voice", 1.0, VOICE_SAMPLE_RATE),
        ("screen:friend", 0.0, 48_000),
    ] {
        mixer.lock().unwrap().insert(
            key.into(),
            PlaybackChannel {
                samples: std::iter::repeat_n([0.25, 0.5], 960).collect(),
                gain,
                rate,
                ..Default::default()
            },
        );
    }
    let deafened = Arc::new(AtomicBool::new(false));
    let mut playback = OutputMixer {
        limiter: Default::default(),
        enabled: Arc::new(AtomicBool::new(true)),
        mixer: mixer.clone(),
        control: Default::default(),
        voice_inbox: Default::default(),
        pending_voice_batch: Default::default(),
        pending_screen_batch: Default::default(),
        deafened: deafened.clone(),
        output_rate: VoiceOutputRate::new(VOICE_SAMPLE_RATE),
        channels: 2,
        echo_render: None,
    };
    let mut output = vec![0.0; 16];
    playback.render_output(&mut output, 0, |sample| sample);
    assert_eq!(output[0], 0.25);
    assert_eq!(output[1], 0.5);
    mixer.lock().unwrap().get_mut("screen:friend").unwrap().gain = 1.0;
    playback.render_output(&mut output, 0, |sample| sample);
    assert!((output[0] - 0.49).abs() < 0.0001);
    assert!((output[1] - 0.98).abs() < 0.0001);
    deafened.store(true, Ordering::Relaxed);
    playback.render_output(&mut output, 0, |sample| sample);
    assert!(output.iter().all(|&sample| sample == 0.0));
}

pub fn a_loud_friend_at_two_hundred_percent_is_limited_after_mixing() {
    let rate = VOICE_SAMPLE_RATE;
    let input = (0..rate)
        .map(|index| {
            let sample = (std::f32::consts::TAU * 1000.0 * index as f32 / rate as f32).sin() * 0.9;
            [sample, sample * 0.5]
        })
        .collect();
    let mixer: Mixer = Arc::new(Mutex::new(HashMap::from([(
        "friend".into(),
        PlaybackChannel {
            samples: input,
            gain: 2.0,
            rate,
            ..Default::default()
        },
    )])));
    let mut output = OutputMixer {
        limiter: super::limiter::PeakLimiter::new(rate),
        enabled: Arc::new(AtomicBool::new(true)),
        mixer,
        control: Default::default(),
        voice_inbox: Default::default(),
        pending_voice_batch: Default::default(),
        pending_screen_batch: Default::default(),
        deafened: Arc::new(AtomicBool::new(false)),
        output_rate: VoiceOutputRate::new(rate),
        channels: 2,
        echo_render: None,
    };
    let mut samples = vec![0.0; rate as usize * 2];
    output.render_output(&mut samples, 0, |sample| sample);
    assert!(
        samples
            .iter()
            .all(|sample| sample.is_finite() && sample.abs() <= 0.980_001)
    );
    for frame in samples.as_chunks::<2>().0 {
        assert!(
            (frame[0] - frame[1] * 2.0).abs() < 0.0001,
            "Limiter must preserve stereo balance"
        );
    }
    assert!(
        samples.iter().any(|sample| *sample > 0.97),
        "Protection must not mute amplified speech"
    );
}

fn test_microphone(rate: u32, channels: usize) -> (MicrophonePacketizer, mpsc::Receiver<Bytes>) {
    let (sender, receiver) = mpsc::channel(8);
    let capture = MicrophonePacketizer {
        limiter: Default::default(),
        resampler: super::voice_resampler::VoiceResampler::new(rate),
        channels,
        pending: vec![],
        sequence: 0,
        session: 123,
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

pub fn microphone_conversion_rejects_out_of_band_sound_before_opus() {
    for rate in [48_000u32, 44_100, 96_000] {
        let (mut capture, _) = test_microphone(rate, 1);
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
