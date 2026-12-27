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
