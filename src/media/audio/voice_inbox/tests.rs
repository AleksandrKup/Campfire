use super::*;
use crate::media::{
    audio::playback::{Mixer, OutputMixer},
    voice_codec::FRAME_SAMPLES,
};
use std::{sync::atomic::AtomicBool, time::Duration};

fn fixture() -> (VoiceInbox, Mixer, OutputMixer) {
    let inbox = VoiceInbox::default();
    let mixer: Mixer = Default::default();
    let output = OutputMixer {
        limiter: Default::default(),
        enabled: Arc::new(AtomicBool::new(true)),
        mixer: mixer.clone(),
        voice_inbox: inbox.clone(),
        pending_voice_batch: Default::default(),
        deafened: Arc::new(AtomicBool::new(false)),
        output_rate: voice_codec::SAMPLE_RATE,
        channels: 2,
        echo_render: None,
    };
    (inbox, mixer, output)
}

fn packets(count: usize) -> Vec<Bytes> {
    let mut encoder = voice_codec::VoiceEncoder::new().unwrap();
    (0..count)
        .map(|sequence| {
            let samples: [i16; FRAME_SAMPLES] = std::array::from_fn(|index| {
                let position = sequence * FRAME_SAMPLES + index;
                (12_000.0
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

#[test]
fn a_busy_output_preserves_received_voice_until_the_next_callback() {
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

#[test]
fn queued_voice_cannot_return_after_reset_removal_or_deafen() {
    for operation in ["reset", "remove", "deafen"] {
        let (inbox, mixer, mut output) = fixture();
        let packet = packets(1).pop().unwrap();
        inbox.receive("friend".into(), &packet, 100);
        match operation {
            "reset" => {
                // Simulate a producer completing after the channel was cleared.
                let stale = inbox.pending.lock().unwrap().pop_front().unwrap();
                inbox.reset();
                inbox.pending.lock().unwrap().push_back(stale);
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

#[test]
fn an_overloaded_inbox_recovers_recent_audio_without_seconds_of_backlog() {
    let (inbox, _, mut output) = fixture();
    for packet in packets(MAX_PENDING_PACKETS * 2 + 1) {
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
