use super::*;
use crate::media::voice_codec::{FRAME_SAMPLES, VoiceEncoder};

fn packet() -> Bytes {
    VoiceEncoder::new()
        .unwrap()
        .encode(
            VoiceHeader {
                session: 42,
                sequence: 0,
            },
            &[0; FRAME_SAMPLES],
        )
        .unwrap()
}

fn remote_route() -> VoiceRoute {
    VoiceRoute {
        channel: Some(VoiceChannel::General),
        epoch: 11,
    }
}

#[test]
fn a_microphone_sender_keeps_its_capture_epoch_after_a_channel_move() {
    let (sender, mut outgoing) = VoiceSender::channel(4);
    sender.select_channel(Some(VoiceChannel::General));
    let original = sender.local_route().current();
    let capture = sender.capture_sender();
    assert!(capture.try_send_packet(packet()));
    sender.select_channel(Some(VoiceChannel::Games));
    assert!(!capture.try_send_packet(packet()));
    assert_ne!(
        outgoing.try_recv().unwrap().route,
        sender.local_route().current()
    );
    assert!(sender.capture_sender().try_send_packet(packet()));
    assert_eq!(
        outgoing.try_recv().unwrap().route,
        sender.local_route().current()
    );
    sender.select_channel(None);
    sender.select_channel(Some(VoiceChannel::General));
    assert_ne!(sender.local_route().current().epoch, original.epoch);
}

#[test]
fn returning_to_a_channel_discards_its_old_listener_queue_without_blocking_the_gui() {
    let (sender, _) = VoiceSender::channel(4);
    sender.select_channel(Some(VoiceChannel::General));
    let local = sender.local_route();
    let before = local.current();
    let source = remote_route();
    let gate = PeerVoiceGate::new(source);
    let queued = QueuedVoice {
        route: source,
        packet: packet(),
    };
    let old_bytes = encode(&queued, before).unwrap();
    let (incoming, receiver) = standard_channel::sync_channel(256);
    let events = VoiceEvents::new(receiver, local.clone());
    for _ in 0..MAX_DISCARDED_PER_POLL {
        assert!(
            incoming
                .try_send(ReceivedVoice::parse("peer", old_bytes.clone(), &gate, before).unwrap())
                .is_ok()
        );
    }
    sender.select_channel(Some(VoiceChannel::Games));
    sender.select_channel(Some(VoiceChannel::General));
    let now = local.current();
    let fresh = encode(&queued, now).unwrap();
    assert!(
        incoming
            .try_send(ReceivedVoice::parse("peer", fresh, &gate, now).unwrap())
            .is_ok()
    );
    assert!(matches!(
        events.try_recv(),
        Err(standard_channel::TryRecvError::Empty)
    ));
    assert_eq!(events.try_recv().unwrap(), ("peer".into(), queued.packet));
}

#[test]
fn replacing_or_stopping_a_connection_invalidates_already_received_frames() {
    let (sender, _) = VoiceSender::channel(4);
    sender.select_channel(Some(VoiceChannel::General));
    let local = sender.local_route().current();
    let source = remote_route();
    let bytes = encode(
        &QueuedVoice {
            route: source,
            packet: packet(),
        },
        local,
    )
    .unwrap();
    let mut gates = PeerVoiceGates::default();
    let old = gates.insert("peer".into(), source);
    let received = ReceivedVoice::parse("peer", bytes.clone(), &old, local).unwrap();
    let new = gates.insert("peer".into(), source);
    old.update(source);
    assert!(!received.accepted_by(local));
    assert!(ReceivedVoice::parse("peer", bytes.clone(), &old, local).is_none());
    assert!(ReceivedVoice::parse("peer", bytes.clone(), &new, local).is_some());
    drop(gates);
    assert!(ReceivedVoice::parse("peer", bytes, &new, local).is_none());
}

#[test]
fn voice_envelopes_reject_legacy_frames_unknown_channels_and_wrong_routes() {
    let source = remote_route();
    let local = VoiceRoute {
        channel: Some(VoiceChannel::General),
        epoch: 22,
    };
    let gate = PeerVoiceGate::new(source);
    let payload = packet();
    let queued = QueuedVoice {
        route: source,
        packet: payload.clone(),
    };
    let bytes = encode(&queued, local).unwrap();
    assert!(ReceivedVoice::parse("peer", bytes.clone(), &gate, local).is_some());
    assert!(ReceivedVoice::parse("peer", payload, &gate, local).is_none());
    for length in 0..HEADER_BYTES + 21 {
        assert!(ReceivedVoice::parse("peer", bytes.slice(..length), &gate, local).is_none());
    }
    for (index, replacement) in [(4, 2), (5, 255)] {
        let mut changed = bytes.to_vec();
        changed[index] = replacement;
        assert!(ReceivedVoice::parse("peer", changed.into(), &gate, local).is_none());
    }
    assert!(
        ReceivedVoice::parse(
            "peer",
            bytes.clone(),
            &gate,
            VoiceRoute { epoch: 23, ..local }
        )
        .is_none()
    );
    let other = VoiceRoute {
        channel: Some(VoiceChannel::Games),
        epoch: 22,
    };
    assert!(ReceivedVoice::parse("peer", bytes, &gate, other).is_none());
    assert!(encode(&queued, other).is_none());
}
