use super::*;
use crate::{
    playback::{Mixer, OutputMixer},
    voice_codec::FRAME_SAMPLES,
    voice_output::VoiceOutputRate,
};
use std::{sync::atomic::AtomicBool, time::Duration};

fn fixture() -> (VoiceInbox, Mixer, OutputMixer) {
    let inbox = VoiceInbox::default();
    let mixer: Mixer = Default::default();
    let output = OutputMixer {
        limiter: Default::default(),
        enabled: Arc::new(AtomicBool::new(true)),
        mixer: mixer.clone(),
        control: Default::default(),
        voice_inbox: inbox.clone(),
        pending_voice_batch: Default::default(),
        pending_screen_batch: Default::default(),
        deafened: Arc::new(AtomicBool::new(false)),
        output_rate: VoiceOutputRate::new(voice_codec::SAMPLE_RATE),
        channels: 2,
        echo_render: None,
    };
    (inbox, mixer, output)
}

fn packets(count: usize) -> Vec<Bytes> {
    tone_packets(count, 12_000.0)
}

fn tone_packets(count: usize, amplitude: f32) -> Vec<Bytes> {
    let mut encoder = voice_codec::VoiceEncoder::new().unwrap();
    (0..count)
        .map(|sequence| {
            let samples: [i16; FRAME_SAMPLES] = std::array::from_fn(|index| {
                let position = sequence * FRAME_SAMPLES + index;
                (amplitude
                    * (std::f32::consts::TAU * 997.0 * position as f32
                        / voice_codec::SAMPLE_RATE as f32)
                        .sin()) as i16
            });
            encoder
                .encode(
                    VoiceHeader {
                        session: 7,
                        sequence: sequence as u64,
                    },
                    &samples,
                )
                .unwrap()
        })
        .collect()
}

pub fn a_busy_output_preserves_received_voice_until_the_next_callback() {
    let (inbox, mixer, mut output) = fixture();
    let packets = packets(3);
    let busy = mixer.lock().unwrap();
    for packet in &packets {
        inbox.receive("friend".into(), packet, 100);
    }
    let mut samples = vec![1.0; FRAME_SAMPLES * 2 * packets.len()];
    output.render_output(&mut samples, 0, |sample| sample);
    assert!(samples.iter().all(|sample| *sample == 0.0));
    drop(busy);
    output.enabled.store(false, Ordering::Relaxed);
    output.render_output(&mut samples, 0, |sample| sample);
    assert!(samples.iter().all(|sample| *sample == 0.0));
    output.enabled.store(true, Ordering::Relaxed);
    std::thread::sleep(Duration::from_millis(80));
    output.render_output(&mut samples, 0, |sample| sample);
    let mut decoder = voice_codec::VoiceDecoder::new().unwrap();
    let expected: Vec<_> = packets
        .iter()
        .flat_map(|packet| {
            let (header, payload) = voice_codec::parse_packet(packet).unwrap();
            decoder.decode(header.sequence, Some(&payload))
        })
        .collect();
    assert!(expected.iter().any(|sample| sample.abs() > 0.01));
    for (actual, expected) in samples.as_chunks::<2>().0.iter().zip(expected) {
        assert_eq!(*actual, [expected.clamp(-1.0, 1.0); 2]);
    }
}

pub fn busy_playback_controls_do_not_silence_voice() {
    let (inbox, _, mut output) = fixture();
    let control = output.control.clone();
    let _busy = control.commands.lock().unwrap();
    for packet in packets(3) {
        inbox.receive("friend".into(), &packet, 100);
    }
    let mut samples = vec![0.0; FRAME_SAMPLES * 2 * 3];
    output.render_output(&mut samples, 0, |sample| sample);
    assert!(samples.iter().any(|sample| sample.abs() > 0.01));
}
pub fn queued_voice_cannot_return_after_reset_removal_or_deafen() {
    for operation in ["reset", "remove", "deafen"] {
        let (inbox, mixer, mut output) = fixture();
        let packet = packets(1).pop().unwrap();
        inbox.receive("friend".into(), &packet, 100);
        match operation {
            "reset" => {
                // Simulate a producer completing after the channel was cleared.
                let stale = inbox
                    .pending
                    .lock()
                    .unwrap()
                    .peers
                    .get_mut("friend")
                    .unwrap()
                    .packets
                    .pop_front()
                    .unwrap();
                inbox.reset();
                inbox.insert(&mut mixer.lock().unwrap(), stale);
            }
            "remove" => inbox.remove_peer("friend"),
            "deafen" => output.deafened.store(true, Ordering::Relaxed),
            _ => unreachable!(),
        }
        std::thread::sleep(Duration::from_millis(80));
        let mut samples = vec![1.0; FRAME_SAMPLES * 2];
        output.render_output(&mut samples, 0, |sample| sample);
        output.deafened.store(false, Ordering::Relaxed);
        output.render_output(&mut samples, 0, |sample| sample);
        assert!(samples.iter().all(|sample| *sample == 0.0), "{operation}");
        assert!(!mixer.lock().unwrap().contains_key("friend"), "{operation}");
    }
}

pub fn an_overloaded_inbox_recovers_recent_audio_without_seconds_of_backlog() {
    let (inbox, _, mut output) = fixture();
    for packet in packets(MAX_PENDING_PACKETS_PER_PEER * 2 + 1) {
        inbox.receive("friend".into(), &packet, 100);
    }
    std::thread::sleep(Duration::from_millis(200));
    let mut samples = vec![0.0; FRAME_SAMPLES * 2 * 20];
    output.render_output(&mut samples, 0, |sample| sample);
    assert!(
        samples[..FRAME_SAMPLES * 2 * 10]
            .iter()
            .any(|sample| sample.abs() > 0.01)
    );
    assert!(
        samples[FRAME_SAMPLES * 2 * 10..]
            .iter()
            .all(|sample| *sample == 0.0)
    );
}

pub fn volume_edits_preserve_pending_speech_and_apply_gain_at_playout() {
    let packets = packets(3);
    for percent in [50, 100, 200] {
        let (inbox, mixer, mut output) = fixture();
        for packet in &packets {
            inbox.receive("friend".into(), packet, 100);
        }
        inbox.set_peer_volume(&mut mixer.lock().unwrap(), "friend", percent);
        let mut decoder = voice_codec::VoiceDecoder::new().unwrap();
        let expected: Vec<_> = packets
            .iter()
            .flat_map(|packet| {
                let (header, payload) = voice_codec::parse_packet(packet).unwrap();
                decoder.decode(header.sequence, Some(&payload))
            })
            .collect();
        let mut pcm = vec![0.0; expected.len() * 2];
        output.render_output(&mut pcm, 0, |sample| sample);
        let amplitude_ratio = (pcm
            .as_chunks::<2>()
            .0
            .iter()
            .map(|stereo| stereo[0].powi(2))
            .sum::<f32>()
            / expected.iter().map(|sample| sample.powi(2)).sum::<f32>())
        .sqrt();
        println!("volume {percent}%: output/reference RMS = {amplitude_ratio:.4}");
        assert!((amplitude_ratio - f32::from(percent) / 100.0).abs() < 0.001);
        for (stereo, original) in pcm.as_chunks::<2>().0.iter().zip(expected) {
            let scaled = original * f32::from(percent) / 100.0;
            assert!((stereo[0] - scaled).abs() < 0.00001 && stereo[0] == stereo[1]);
        }
    }
}

pub fn peak_protection_limits_boost_on_already_loud_voice() {
    let loud = tone_packets(3, 30_000.0);
    let render = |percent| {
        let (inbox, mixer, mut output) = fixture();
        for packet in &loud {
            inbox.receive("friend".into(), packet, 100);
        }
        inbox.set_peer_volume(&mut mixer.lock().unwrap(), "friend", percent);
        let mut pcm = vec![0.0; FRAME_SAMPLES * 2 * loud.len()];
        output.render_output(&mut pcm, 0, |sample| sample);
        assert!(pcm.iter().all(|sample| sample.abs() <= 0.980_001));
        let steady = &pcm[FRAME_SAMPLES * 2..];
        (steady.iter().map(|x| x * x).sum::<f32>() / steady.len() as f32).sqrt()
    };
    let gain_db = 20.0 * (render(200) / render(100)).log10();
    println!("Loud 997 Hz tone, 100% to 200%: {gain_db:.2} dB after peak protection");
    assert!((0.0..3.0).contains(&gain_db));
}

pub fn unmuting_does_not_replay_speech_queued_before_or_during_mute() {
    let loud = packets(3);
    let (inbox, mixer, mut output) = fixture();
    for packet in &loud {
        inbox.receive("friend".into(), packet, 100);
    }
    inbox.set_peer_volume(&mut mixer.lock().unwrap(), "friend", 0);
    for packet in &loud {
        inbox.receive("friend".into(), packet, 0);
    }
    inbox.set_peer_volume(&mut mixer.lock().unwrap(), "friend", 200);
    let mut pcm = vec![-1.0; FRAME_SAMPLES * 2 * loud.len()];
    output.render_output(&mut pcm, 0, |sample| sample);
    assert!(pcm.iter().all(|sample| *sample == 0.0));
}

pub fn playback_preserves_voice_tones_without_audible_resampling_images() {
    use std::f64::consts::TAU;
    let mut encoder = voice_codec::VoiceEncoder::new().unwrap();
    let packets: Vec<_> = (0..52)
        .map(|sequence| {
            let pcm: [i16; FRAME_SAMPLES] = std::array::from_fn(|index| {
                let t =
                    (sequence * FRAME_SAMPLES + index) as f64 / f64::from(voice_codec::SAMPLE_RATE);
                (5000.0 * ((TAU * 3000.0 * t).sin() + (TAU * 12000.0 * t).sin())) as i16
            });
            encoder
                .encode(
                    VoiceHeader {
                        session: 19,
                        sequence: sequence as u64,
                    },
                    &pcm,
                )
                .unwrap()
        })
        .collect();
    let mut reference = voice_codec::VoiceDecoder::new().unwrap();
    let decoded: Vec<_> = packets
        .iter()
        .take(50)
        .enumerate()
        .flat_map(|(sequence, packet)| {
            let (_, payload) = voice_codec::parse_packet(packet).unwrap();
            reference.decode(sequence as u64, Some(&payload))
        })
        .collect();
    let amplitude = |samples: &[f32], rate: u32, frequency: f64| {
        let (mut real, mut imaginary) = (0.0, 0.0);
        for (i, &sample) in samples.iter().enumerate() {
            let phase = TAU * frequency * i as f64 / f64::from(rate);
            real += f64::from(sample) * phase.cos();
            imaginary += f64::from(sample) * phase.sin();
        }
        real.hypot(imaginary) * 2.0 / samples.len() as f64
    };
    let mut failures = Vec::new();
    for rate in [44_100u32, 48_000, 96_000] {
        let (inbox, _, mut output) = fixture();
        output.output_rate = VoiceOutputRate::new(rate);
        output.channels = 1;
        // Use a regular arrival schedule independent of the test runner's speed.
        let epoch = Instant::now() - Duration::from_secs(2);
        let receive = |sequence: usize| {
            inbox.receive("friend".into(), &packets[sequence], 100);
            inbox
                .pending
                .lock()
                .unwrap()
                .peers
                .get_mut("friend")
                .unwrap()
                .packets
                .back_mut()
                .unwrap()
                .arrived_at = epoch + voice_codec::FRAME_DURATION * sequence as u32;
        };
        receive(0);
        receive(1);
        let mut rendered = vec![0.0; rate as usize];
        for (index, block) in rendered.chunks_exact_mut(rate as usize / 50).enumerate() {
            receive(index + 2);
            // Device callbacks need not end on an Opus packet boundary.
            for callback in block.chunks_mut(193) {
                output.render_output(callback, 0, |sample| sample);
            }
        }
        let stable = &rendered[rate as usize / 2..];
        for original in [3000.0, 12000.0] {
            let wanted = amplitude(stable, rate, original);
            let direct = amplitude(
                &decoded[voice_codec::SAMPLE_RATE as usize / 2..],
                voice_codec::SAMPLE_RATE,
                original,
            );
            assert!(direct > 0.025, "Missing original tone at {original} Hz");
            let image = if rate == voice_codec::SAMPLE_RATE {
                0.0
            } else {
                amplitude(stable, rate, f64::from(voice_codec::SAMPLE_RATE) - original)
            };
            let image_db = 20.0 * (image / wanted).log10();
            let level_db = 20.0 * (wanted / direct).log10();
            println!(
                "output {rate} Hz, tone {original} Hz: image {image_db:.1} dBc, level {level_db:.2} dB"
            );
            if image_db > -45.0 || level_db.abs() > 0.5 || !wanted.is_finite() || wanted <= 0.0 {
                failures.push((rate, original, image_db, level_db));
            }
        }
    }
    assert!(
        failures.is_empty(),
        "Unexpected voice output spectrum: {failures:?}"
    );
}

/// Exercise the real Opus/mixer inbox with normal speakers and one bursting source.
pub fn a_bursting_or_repeated_source_cannot_evict_other_speakers() {
    let encoded = packets(MAX_PENDING_PACKETS_PER_PEER + 1);
    for normal_speakers in [10, 19] {
        let (inbox, mixer, mut output) = fixture();
        let allowed: HashSet<_> = (0..normal_speakers)
            .map(|peer| format!("speaker-{peer}"))
            .chain(["burst".into()])
            .collect();
        inbox.retain_peers(&allowed);
        for peer in 0..normal_speakers {
            for packet in &encoded[..3] {
                inbox.receive(format!("speaker-{peer}"), packet, 100);
            }
        }
        for sequence in 0..512_u64 {
            let mut packet = encoded[0].to_vec();
            packet[12..20].copy_from_slice(&sequence.to_be_bytes());
            inbox.receive("burst".into(), &Bytes::from(packet), 100);
        }
        for _ in 0..1024 {
            inbox.receive("burst".into(), &encoded[0], 100);
        }
        {
            let pending = inbox.pending.lock().unwrap();
            assert_eq!(
                pending.peers["burst"].packets.len(),
                MAX_PENDING_PACKETS_PER_PEER
            );
            for peer in 0..normal_speakers {
                assert_eq!(pending.peers[&format!("speaker-{peer}")].packets.len(), 3);
            }
        }
        let mut batch = VecDeque::new();
        inbox.take_pending(&mut batch);
        let first_round: HashSet<_> = batch
            .iter()
            .take(normal_speakers + 1)
            .map(|packet| packet.peer.clone())
            .collect();
        assert_eq!(
            first_round, allowed,
            "one packet per source before second packet from any source"
        );
        let epoch = Instant::now() - Duration::from_secs(2);
        for mut received in batch {
            if received.peer != "burst" {
                received.arrived_at =
                    epoch + voice_codec::FRAME_DURATION * received.header.sequence as u32;
            }
            inbox.insert(&mut mixer.lock().unwrap(), received);
        }
        let mut samples = vec![0.0; FRAME_SAMPLES]; // 10 ms stereo.
        output.render_output(&mut samples, 0, |sample| sample);
        let channels = mixer.lock().unwrap();
        for peer in 0..normal_speakers {
            let channel = &channels[&format!("speaker-{peer}")];
            assert!(channel.voice_playback.is_some());
            assert_eq!(channel.samples.len(), FRAME_SAMPLES / 2);
        }
        assert!(samples.iter().all(|sample| sample.is_finite()));
        assert!(samples.iter().any(|sample| sample.abs() > 0.01));
    }
}

pub fn voice_cleanup_revokes_drained_packets_and_preserves_screen_audio() {
    use crate::playback::{PlaybackChange, PlaybackChannel};
    let encoded = packets(3);
    let (inbox, mixer, mut output) = fixture();
    mixer.lock().unwrap().extend([
        ("screen:friend".into(), PlaybackChannel::default()),
        ("__activity".into(), PlaybackChannel::default()),
    ]);
    for cycle in 0..40 {
        let peer = format!("departing-{cycle}");
        let allowed = HashSet::from([peer.clone()]);
        inbox.retain_peers(&allowed);
        output
            .control
            .push(PlaybackChange::RetainVoice(allowed.clone()));
        for packet in &encoded {
            inbox.receive(peer.clone(), packet, 100);
        }
        let mut samples = vec![0.0; FRAME_SAMPLES];
        output.render_output(&mut samples, 0, |sample| sample);
        assert!(mixer.lock().unwrap()[&peer].voice_playback.is_some());
        let mut next = encoded[0].to_vec();
        next[12..20].copy_from_slice(&3_u64.to_be_bytes());
        let next = Bytes::from(next);
        inbox.receive(peer.clone(), &next, 100);
        let mut drained = VecDeque::new();
        inbox.take_pending(&mut drained);
        let stale = drained.pop_front().unwrap();
        inbox.retain_peers(&HashSet::new());
        output
            .control
            .push(PlaybackChange::RetainVoice(HashSet::new()));
        inbox.receive(peer.clone(), &next, 100);
        assert!(inbox.pending.lock().unwrap().peers.is_empty());
        // Rejoining the same identity must not reactivate the previous lease.
        inbox.retain_peers(&allowed);
        inbox.insert(&mut mixer.lock().unwrap(), stale);
        output.render_output(&mut samples, 0, |sample| sample);
        let channels = mixer.lock().unwrap();
        assert!(!channels.contains_key(&peer));
        assert_eq!(channels.len(), 2);
        assert!(channels.contains_key("screen:friend") && channels.contains_key("__activity"));
    }
}

pub fn inbox_deduplicates_before_and_after_drain_without_rejecting_reordering() {
    let (inbox, mixer, mut output) = fixture();
    let encoded = packets(5);
    for index in [0, 2, 1, 2, 0, 1] {
        inbox.receive("friend".into(), &encoded[index], 100);
    }
    assert_eq!(
        inbox.pending.lock().unwrap().peers["friend"].packets.len(),
        3
    );
    output.render_output(&mut [0.0; 2], 0, |sample| sample);
    for index in [0, 2, 1] {
        inbox.receive("friend".into(), &encoded[index], 100);
    }
    assert!(
        inbox.pending.lock().unwrap().peers["friend"]
            .packets
            .is_empty()
    );
    let old = encoded[4].clone();
    let mut new = encoded[0].to_vec();
    new[4..12].copy_from_slice(&99_u64.to_be_bytes());
    inbox.receive("friend".into(), &Bytes::from(new), 100);
    inbox.receive("friend".into(), &old, 100);
    assert_eq!(
        inbox.pending.lock().unwrap().peers["friend"].packets.len(),
        1
    );
    output.render_output(&mut [0.0; 2], 0, |sample| sample);
    assert_eq!(mixer.lock().unwrap()["friend"].session, Some(99));
}
