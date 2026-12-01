use campfire_networking::test_support::{MAX_CASE_BYTES, MutationCorpus};

#[test]
fn media_mutations_preserve_parser_invariants_and_finite_software_audio() {
    exercise_media(5_000, 0xca6f_1ae0);
}

#[test]
#[ignore = "Explicit 250000-case software parser campaign; no network or devices"]
fn extended_media_parser_mutation_campaign() {
    exercise_media(250_000, 0xca6f_1ae1);
}

#[test]
fn mutation_seed_reproduces_the_same_bounded_inputs() {
    let make =
        || MutationCorpus::new(42, vec![vec![], vec![0; MAX_CASE_BYTES]], 100).collect::<Vec<_>>();
    let inputs = make();
    assert_eq!(inputs, make());
    assert!(inputs.iter().all(|input| input.len() <= MAX_CASE_BYTES));
}

fn exercise_media(cases: usize, seed: u64) {
    use crate::media::video::EncodedVideoPacket;
    use bytes::Bytes;
    use campfire_audio::voice_codec;
    let video = EncodedVideoPacket {
        session: 1,
        sequence: u64::MAX,
        timestamp: 0,
        width: 3840,
        height: 2160,
        keyframe: true,
        payload: Bytes::from_static(&[0, 0, 0, 1, 0x65, 1]),
    }
    .pack()
    .unwrap();
    let voice = voice_codec::VoiceEncoder::new()
        .unwrap()
        .encode(
            voice_codec::VoiceHeader {
                session: 2,
                sequence: u64::MAX,
            },
            &[0; voice_codec::FRAME_SAMPLES],
        )
        .unwrap();
    let seeds = vec![
        vec![],
        video.to_vec(),
        voice.to_vec(),
        vec![0xff; 980],
        vec![0; 276],
    ];
    let mut decoder = voice_codec::VoiceDecoder::new().unwrap();
    let mut accepted_video = 0;
    let mut accepted_voice = 0;
    for (index, input) in MutationCorpus::new(seed, seeds, cases).enumerate() {
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let bytes = Bytes::from(input);
            if let Ok(packet) = EncodedVideoPacket::parse(bytes.clone()) {
                let repacked = packet.pack().unwrap();
                let restored = EncodedVideoPacket::parse(repacked).unwrap();
                assert_eq!(restored.payload, packet.payload);
                assert_eq!(
                    (restored.width, restored.height),
                    (packet.width, packet.height)
                );
                accepted_video += 1;
            }
            if let Some((header, payload)) = voice_codec::parse_packet(&bytes) {
                let samples = decoder.decode(header.sequence, Some(&payload));
                assert!(samples.iter().all(|sample| sample.is_finite()));
                accepted_voice += 1;
            }
        }));
        assert!(
            result.is_ok(),
            "Media mutation failed: seed={seed}, case={index}"
        );
    }
    assert!(accepted_video > 0 && accepted_voice > 0);
    println!(
        "Media mutation seed={seed}, cases={cases}, accepted video={accepted_video}, voice={accepted_voice}"
    );
}
