use super::*;
use campfire_application::notifications::Sounds;

fn channel() -> PlaybackChannel {
    PlaybackChannel {
        voice_playback: Some(VoicePlayback {
            decoder: voice_codec::VoiceDecoder::new().unwrap(),
            buffer: Default::default(),
            history: Default::default(),
        }),
        gain: 1.25,
        ..PlaybackChannel::default()
    }
}

fn output_mixer() -> OutputMixer {
    OutputMixer {
        limiter: Default::default(),
        enabled: Arc::new(AtomicBool::new(true)),
        mixer: Default::default(),
        control: Default::default(),
        voice_inbox: Default::default(),
        pending_voice_batch: Default::default(),
        pending_screen_batch: Default::default(),
        deafened: Arc::new(AtomicBool::new(false)),
        output_rate: VoiceOutputRate::new(VOICE_SAMPLE_RATE),
        channels: 2,
        echo_render: None,
    }
}

fn voice_packet(session: u64, sequence: u64) -> Bytes {
    let mut packet = voice_codec::VoiceHeader { session, sequence }
        .encode()
        .to_vec();
    packet.extend([0xf8, 0xff, 0xfe]); // Opus silence.
    Bytes::from(packet)
}

fn buffered_sequences(channel: &mut PlaybackChannel) -> Vec<u64> {
    let buffer = &mut channel.voice_playback.as_mut().unwrap().buffer;
    let now = Instant::now() + Duration::from_secs(1);
    std::iter::from_fn(|| buffer.pop_packet(now))
        .filter_map(|packet| packet.payload.map(|_| packet.sequence))
        .collect()
}

#[test]
fn playback_flush_preserves_retired_microphones_and_duplicate_history() {
    let mut output = output_mixer();
    let inbox = output.voice_inbox.clone();
    for session in [11, 22] {
        inbox.receive("peer".into(), &voice_packet(session, 0), 100);
        output.render_output(&mut [], 0, |sample| sample);
    }
    let previous = inbox.generation();
    output.control.discard_playback(&inbox, &Mutex::default());
    // A repeat, a reordered packet from the retired microphone, and a
    // producer that was waiting for the volume lock across the flush.
    inbox.receive("peer".into(), &voice_packet(22, 0), 100);
    inbox.receive("peer".into(), &voice_packet(22, 1), 100);
    inbox.receive("peer".into(), &voice_packet(11, 8), 100);
    inbox.receive_in_generation("peer".into(), &voice_packet(33, 0), 100, previous);
    inbox.receive("peer".into(), &voice_packet(22, 2), 100);
    output.render_output(&mut [], 0, |sample| sample);
    let mut channels = output.mixer.lock().unwrap();
    let peer = channels.get_mut("peer").unwrap();
    assert_eq!(peer.session, Some(22));
    assert_eq!(buffered_sequences(peer), [1, 2]);
}

#[test]
fn delayed_roster_filter_keeps_the_rejoining_speakers_first_packets() {
    let mut output = output_mixer();
    let inbox = output.voice_inbox.clone();
    let control = output.control.clone();
    let both = HashSet::from(["first".to_owned(), "second".to_owned()]);
    inbox.retain_peers(&both);
    for peer in &both {
        inbox.receive(peer.clone(), &voice_packet(7, 0), 100);
    }
    output.render_output(&mut [], 0, |sample| sample);
    for allowed in [HashSet::from(["first".to_owned()]), both] {
        inbox.retain_peers(&allowed);
        control.push(PlaybackChange::RetainVoice(allowed));
    }
    let busy = control.commands.lock().unwrap();
    for sequence in [8, 9] {
        inbox.receive("second".into(), &voice_packet(7, sequence), 100);
    }
    output.render_output(&mut [], 0, |sample| sample);
    drop(busy);
    output.render_output(&mut [], 0, |sample| sample);
    let mut channels = output.mixer.lock().unwrap();
    assert_eq!(buffered_sequences(channels.get_mut("first").unwrap()), [0]);
    assert_eq!(
        buffered_sequences(channels.get_mut("second").unwrap()),
        [8, 9]
    );
}

#[test]
fn failing_output_discards_old_media_before_the_first_replacement_callback() {
    for failed in [false, true] {
        let mut output = output_mixer();
        let control = output.control.clone();
        let inbox = output.voice_inbox.clone();
        let input = Arc::new(ScreenAudioInput::new(output.deafened.clone()));
        let screens = Mutex::new(HashMap::from([("peer".into(), input.clone())]));
        control.push(PlaybackChange::WatchScreen("peer".into(), input, 1.0));
        {
            let mut channels = output.mixer.lock().unwrap();
            channels.insert("peer".into(), channel());
            control.apply(&mut channels);
            for channel in channels.values_mut() {
                channel.samples.extend([[0.25; 2]; 20]);
            }
        }
        control.start_replacement(failed, &inbox, &screens, || {
            let mut first = [0.0; 8];
            output.render_output(&mut first, 0, |sample| sample);
            assert!(first.iter().all(|sample| (*sample == 0.0) == failed));
            inbox.receive("fresh".into(), &voice_packet(42, 0), 100);
        });
        output.render_output(&mut [], 0, |sample| sample);
        let mut channels = output.mixer.lock().unwrap();
        assert!(channels.contains_key("screen:peer"));
        assert_eq!(buffered_sequences(channels.get_mut("fresh").unwrap()), [0]);
    }
}

// One source sample at a time, independent of the block mixer. Include a
// wrapped queue, callbacks that end mid-packet, silence and output changes.
#[test]
fn blocks_match_scalar_output_across_device_changes_and_silence() {
    let now = Instant::now();
    let mut actual = channel();
    let mut reference = channel();
    for (rate, input, frames) in [
        (48_000, 1047, 511),
        (48_000, 820, 1307),
        (44_100, 440, 590),
        (96_000, 313, 641),
        (8_000, 123, 357),
        (48_000, 777, 851),
        (16_000, 38, 99),
    ] {
        let output = VoiceOutputRate::new(rate);
        let source = (0..input).map(|i| [((i % 39) as f32 - 19.0) / 80.0; 2]);
        actual.samples.extend(source.clone());
        reference.samples.extend(source);
        let mut block = vec![[0.03, -0.02]; frames];
        for chunk in block.chunks_mut(480) {
            actual.mix_into(chunk, &output, now);
        }
        let history = &mut reference.voice_playback.as_mut().unwrap().history;
        for value in block {
            reference.phase += f64::from(reference.rate) / f64::from(rate);
            while reference.phase >= 1.0 {
                reference.phase -= 1.0;
                reference.current = reference.samples.pop_front().unwrap_or([0.0; 2]);
                history.push(reference.current[0]);
            }
            let sample =
                output.sample(history, reference.current[0], reference.phase) * reference.gain;
            assert_eq!(value, [0.03 + sample, -0.02 + sample], "output rate {rate}");
        }
        assert_eq!(actual.samples, reference.samples);
        assert_eq!(actual.current, reference.current);
    }
}

#[test]
fn cancelling_pending_or_playing_ringtones_never_silences_a_call() {
    use PlaybackChange::*;
    let control = MixerControl::default();
    let mut channels = HashMap::from([("voice".into(), channel())]);
    for _ in 0..100 {
        control.push(Notification("__ring", vec![[0.3; 2]; 20], 70));
        control.push(Notification("__activity", vec![[0.1; 2]; 20], 80));
    }
    control.push(StopNotification("__ring"));
    assert_eq!(control.commands.lock().unwrap().len(), 2);
    control.apply(&mut channels);
    assert!(!channels.contains_key("__ring"));
    assert_eq!(channels["__activity"].samples.len(), 20);
    control.push(Notification("__ring", vec![[0.3; 2]; 20], 70));
    control.apply(&mut channels);
    assert_eq!(channels["__ring"].samples.len(), 20);
    control.configure_notifications(Sounds {
        ringtone: false,
        ..Default::default()
    });
    control.configure_notifications(Sounds::default());
    control.apply(&mut channels);
    assert!(!channels.contains_key("__ring"));
    assert!(channels["voice"].voice_playback.is_some());
    assert_eq!(channels["voice"].gain, 1.25);
}

#[test]
fn pending_slider_updates_keep_mute_and_filter_out_departed_peers() {
    use PlaybackChange::*;
    let control = MixerControl::default();
    let mut channels = HashMap::from([("first".into(), channel()), ("second".into(), channel())]);
    control.push(VoiceGain("first".into(), 0));
    for percent in 1..=200 {
        control.push(VoiceGain("first".into(), percent));
        control.push(ScreenGain("first".into(), f32::from(percent) / 100.0));
    }
    control.push(RetainVoice(HashSet::from(["first".to_owned()])));
    control.push(RetainVoice(HashSet::from([
        "first".to_owned(),
        "second".to_owned(),
    ])));
    assert_eq!(control.commands.lock().unwrap().len(), 4);
    control.apply(&mut channels);
    assert!(channels["first"].voice_playback.is_none());
    assert_eq!(channels["first"].gain, 2.0);
    assert!(!channels.contains_key("second"));
}

fn screen_packet(session: u64, sequence: u64) -> Bytes {
    let mut bytes = Vec::from(*b"CFA2");
    bytes.extend(session.to_be_bytes());
    bytes.extend(sequence.to_be_bytes());
    bytes.extend([32; screen_audio::FRAME_SAMPLES * 4]);
    Bytes::from(bytes)
}

#[test]
fn rewatch_accepts_a_continuing_stream_and_ignores_a_late_previous_session() {
    use PlaybackChange::{UnwatchScreen, WatchScreen};

    let mut output = output_mixer();
    let mut frame = [0.0; 2];
    for (session, start) in [(7, 100), (3, 0), (3, 180)] {
        let input = Arc::new(ScreenAudioInput::new(output.deafened.clone()));
        output
            .control
            .push(WatchScreen("peer".into(), input.clone(), 1.0));
        input.submit(screen_packet(session, start));
        if start == 0 {
            for _ in 0..2 {
                input.submit(screen_packet(7, 127));
                output.render_output(&mut [], 0, |sample| sample);
            }
        }
        for offset in 1..8 {
            input.submit(screen_packet(session, start + offset));
        }
        output.render_output(&mut frame, 0, |sample| sample);
        assert!(frame[0] > 0.0);
        assert_eq!(
            output.mixer.lock().unwrap()["screen:peer"].session,
            Some(session)
        );
        output.control.push(UnwatchScreen("peer".into()));
    }
}

#[test]
fn rewatch_keeps_the_first_frame_across_two_distinct_late_packets_in_either_order() {
    for arrivals in [[(3, 0), (7, 127), (7, 128)], [(7, 127), (7, 128), (3, 0)]] {
        let mut output = output_mixer();
        let input = Arc::new(ScreenAudioInput::new(output.deafened.clone()));
        output.control.push(PlaybackChange::WatchScreen(
            "peer".into(),
            input.clone(),
            1.0,
        ));
        let mut frame = [0.0; 2];
        for (session, sequence) in arrivals {
            input.submit(screen_packet(session, sequence));
            output.render_output(&mut frame, 0, |sample| sample);
            assert_eq!(frame, [0.0; 2]);
            assert!(
                output.mixer.lock().unwrap()["screen:peer"]
                    .retired_sessions
                    .is_empty()
            );
        }
        for sequence in 1..8 {
            input.submit(screen_packet(3, sequence));
        }
        output.render_output(&mut frame, 0, |sample| sample);
        assert!(frame[0] > 0.0);
        {
            let mixer = output.mixer.lock().unwrap();
            let screen = &mixer["screen:peer"];
            assert_eq!(screen.session, Some(3));
            assert_eq!(
                screen
                    .screen_playback
                    .as_ref()
                    .unwrap()
                    .buffer
                    .played_through(),
                Some(0)
            );
        }
        for sequence in 129..137 {
            input.submit(screen_packet(7, sequence));
        }
        output.render_output(&mut frame, 0, |sample| sample);
        assert_eq!(output.mixer.lock().unwrap()["screen:peer"].session, Some(3));
    }
}

#[test]
fn confirmed_screen_switch_keeps_the_first_packet_across_callbacks() {
    let mut output = output_mixer();
    let input = Arc::new(ScreenAudioInput::new(output.deafened.clone()));
    output.control.push(PlaybackChange::WatchScreen(
        "peer".into(),
        input.clone(),
        1.0,
    ));
    input.submit(screen_packet(7, 500));
    input.submit(screen_packet(4, 0));
    output.render_output(&mut [], 0, |sample| sample);
    for sequence in 1..8 {
        input.submit(screen_packet(4, sequence));
    }
    input.submit(screen_packet(7, 501));
    let mut frame = [0.0; 2];
    output.render_output(&mut frame, 0, |sample| sample);
    assert!(frame[0] > 0.0);
    assert_eq!(output.mixer.lock().unwrap()["screen:peer"].session, Some(4));
}

#[test]
fn rapid_deafen_discards_stale_media_but_keeps_subscriptions_and_fresh_packets() {
    let packet = |sequence| screen_packet(7, sequence);
    for callback_while_muted in [false, true] {
        let control = MixerControl::default();
        let deafened = Arc::new(AtomicBool::new(false));
        let input = Arc::new(ScreenAudioInput::new(deafened.clone()));
        let inputs = Mutex::new(HashMap::from([("peer".into(), input.clone())]));
        let mut channels = HashMap::from([("peer".into(), channel())]);
        control.push(PlaybackChange::WatchScreen(
            "peer".into(),
            input.clone(),
            0.75,
        ));
        control.apply(&mut channels);
        for sequence in 0..10 {
            input.submit(packet(sequence));
        }
        let mut batch = VecDeque::new();
        let screen = channels.get_mut("screen:peer").unwrap();
        screen.drain_screen_audio(&mut batch, false);
        screen.refill(Instant::now());
        assert!(!screen.samples.is_empty());
        for playback in channels.values_mut() {
            playback.samples.extend([[0.5; 2]; 20]);
            playback.current = [0.2; 2];
            playback.phase = 0.6;
        }
        input.submit(packet(10));
        deafened.store(true, Ordering::Release);
        control.discard_playback(&Default::default(), &inputs);
        input.submit(packet(11));
        let _busy = control.commands.lock().unwrap();
        if callback_while_muted {
            control.apply(&mut channels);
        }
        deafened.store(false, Ordering::Release);
        input.submit(packet(12));
        control.apply(&mut channels);
        let voice = &channels["peer"];
        assert!(voice.voice_playback.is_none());
        assert_eq!(voice.gain, 1.25);
        let rate = VoiceOutputRate::new(48_000);
        let mut samples = [[0.0; 2]; 48];
        for playback in channels.values_mut() {
            assert!(playback.samples.is_empty());
            assert_eq!(playback.phase, 0.0);
            assert_eq!(playback.current, [0.0; 2]);
            playback.mix_into(&mut samples, &rate, Instant::now());
        }
        assert_eq!(samples, [[0.0; 2]; 48]);
        let screen = &channels["screen:peer"];
        assert_eq!(screen.gain, 0.75);
        let retained = &screen.screen_playback.as_ref().unwrap().input;
        assert!(Arc::ptr_eq(&input, retained));
        retained.take(&mut batch);
        assert_eq!(batch.len(), 1);
        assert_eq!(batch[0].sequence, 12);
    }
}
