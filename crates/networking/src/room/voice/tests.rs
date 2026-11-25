use super::*;
use campfire_audio::voice_codec::{FRAME_SAMPLES, VoiceEncoder};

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
    route(VoiceChannel::General, 11)
}

fn route(channel: VoiceChannel, epoch: u64) -> VoiceRoute {
    VoiceRoute::Joined {
        channel,
        epoch: NonZeroU64::new(epoch).unwrap(),
    }
}

pub(crate) fn presence_retains_its_legacy_voice_fields_and_normalizes_detached_routes() {
    use super::super::Presence;
    use serde_json::{Value, json};

    let mut presence: Presence = serde_json::from_value(json!({
        "voice": true,
        "voice_channel": "games",
        "voice_epoch": 17,
        "speaking": true
    }))
    .unwrap();
    let joined = route(VoiceChannel::Games, 17);
    assert_eq!(presence.voice_route(), joined);
    presence.set_voice_route(joined);
    let encoded = serde_json::to_value(presence).unwrap();
    assert_eq!(encoded["voice"], true);
    assert_eq!(encoded["voice_channel"], "games");
    assert_eq!(encoded["voice_epoch"], 17);
    assert_eq!(encoded["speaking"], true);

    for (voice, channel, epoch) in [
        (false, Some("games"), 17),
        (true, None, 17),
        (true, Some("games"), 0),
    ] {
        let mut presence: Presence = serde_json::from_value(json!({
            "voice": voice,
            "voice_channel": channel,
            "voice_epoch": epoch,
            "speaking": true
        }))
        .unwrap();
        assert_eq!(presence.voice_route(), VoiceRoute::Detached);
        presence.set_voice_route(presence.voice_route());
        let encoded = serde_json::to_value(presence).unwrap();
        assert_eq!(encoded["voice"], false);
        assert_eq!(encoded["voice_channel"], Value::Null);
        assert_eq!(encoded["voice_epoch"], 0);
        assert_eq!(encoded["speaking"], false);
    }
}

pub(crate) fn real_quic_keeps_voice_channels_separate_and_moves_a_speaker_without_old_capture_frames()
 {
    use crate::room::{self, Event, RoomHandle};
    use room::tests::event_matching;
    let root = crate::storage::initialize()
        .unwrap()
        .settings
        .join("Diagnostics")
        .join(format!(
            "voice-channels-{}",
            crate::identifiers::random_id()
        ));
    let settings = |name: &str| {
        let directory = root.join(name).join("DataCampfire/Settings");
        std::fs::create_dir_all(&directory).unwrap();
        directory
    };
    let host =
        room::start_automatically_approved_fixture(settings("host"), "Host".into(), None, true);
    let Event::Ready {
        invite,
        own_id: host_id,
    } = event_matching(&host, |event| matches!(event, Event::Ready { .. }))
    else {
        unreachable!()
    };
    let first = room::start_automatically_approved_fixture(
        settings("first"),
        "First".into(),
        Some(invite.clone()),
        true,
    );
    let Event::Ready {
        own_id: first_id, ..
    } = event_matching(&first, |event| matches!(event, Event::Ready { .. }))
    else {
        unreachable!()
    };
    let second = room::start_automatically_approved_fixture(
        settings("second"),
        "Second".into(),
        Some(invite),
        true,
    );
    let Event::Ready {
        own_id: second_id, ..
    } = event_matching(&second, |event| matches!(event, Event::Ready { .. }))
    else {
        unreachable!()
    };
    for handle in [&host, &first, &second] {
        event_matching(
            handle,
            |event| matches!(event, Event::Members(members) if members.len() == 3),
        );
    }
    let mut expected = HashMap::from([
        (host_id.clone(), VoiceChannel::General),
        (first_id.clone(), VoiceChannel::General),
        (second_id.clone(), VoiceChannel::Games),
    ]);
    let converged = |handle: &RoomHandle, channels: &HashMap<String, VoiceChannel>| {
        event_matching(
            handle,
            |event| matches!(event, Event::Members(members) if members.len() == 3 && members.iter().all(|member| member.presence.voice && member.presence.voice_channel == channels.get(&member.address.id.to_string()).copied())),
        );
    };
    host.audio.select_channel(Some(VoiceChannel::General));
    first.audio.select_channel(Some(VoiceChannel::General));
    second.audio.select_channel(Some(VoiceChannel::Games));
    for handle in [&host, &first, &second] {
        converged(handle, &expected);
    }
    let original_capture = host.audio.capture_sender();
    let bytes = packet();
    host.audio.blocking_send(bytes.clone()).unwrap();
    assert_eq!(
        first
            .audio_events
            .recv_timeout(Duration::from_secs(3))
            .unwrap(),
        (host_id.clone(), bytes.clone())
    );
    assert!(matches!(
        second.audio_events.recv_timeout(Duration::from_millis(100)),
        Err(standard_channel::RecvTimeoutError::Timeout)
    ));
    second.audio.blocking_send(bytes.clone()).unwrap();
    assert!(matches!(
        host.audio_events.recv_timeout(Duration::from_millis(100)),
        Err(standard_channel::RecvTimeoutError::Timeout)
    ));
    assert!(matches!(
        first.audio_events.recv_timeout(Duration::from_millis(100)),
        Err(standard_channel::RecvTimeoutError::Timeout)
    ));
    host.audio.select_channel(Some(VoiceChannel::Games));
    expected.insert(host_id.clone(), VoiceChannel::Games);
    for handle in [&host, &first, &second] {
        converged(handle, &expected);
    }
    assert!(!original_capture.try_send_packet(bytes.clone()));
    host.audio.blocking_send(bytes.clone()).unwrap();
    assert_eq!(
        second
            .audio_events
            .recv_timeout(Duration::from_secs(3))
            .unwrap(),
        (host_id.clone(), bytes.clone())
    );
    assert!(matches!(
        first.audio_events.recv_timeout(Duration::from_millis(100)),
        Err(standard_channel::RecvTimeoutError::Timeout)
    ));
    first.audio.select_channel(Some(VoiceChannel::Games));
    expected.insert(first_id.clone(), VoiceChannel::Games);
    for handle in [&host, &first, &second] {
        converged(handle, &expected);
    }
    host.audio.blocking_send(bytes.clone()).unwrap();
    assert_eq!(
        first
            .audio_events
            .recv_timeout(Duration::from_secs(3))
            .unwrap(),
        (host_id.clone(), bytes.clone())
    );
    assert_eq!(
        second
            .audio_events
            .recv_timeout(Duration::from_secs(3))
            .unwrap(),
        (host_id, bytes)
    );
    let old_first = first.audio.capture_sender();
    first.audio.select_channel(None);
    assert!(!old_first.try_send_packet(packet()));
    // A stale UI command cannot reopen a route after the listener has left.
    first
        .commands
        .blocking_send(room::Command::Presence(room::Presence {
            voice: true,
            voice_channel: Some(VoiceChannel::Games),
            voice_epoch: 123,
            ..Default::default()
        }))
        .unwrap();
    event_matching(
        &host,
        |event| matches!(event, Event::Members(members) if members.iter().any(|member| member.address.id.to_string() == first_id && !member.presence.voice)),
    );
    second.stop_and_wait().unwrap();
    first.stop_and_wait().unwrap();
    host.stop_and_wait().unwrap();
}

pub(crate) fn a_microphone_sender_keeps_its_capture_epoch_after_a_channel_move() {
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
    assert_ne!(sender.local_route().current().epoch(), original.epoch());
}

pub(crate) fn returning_to_a_channel_discards_its_old_listener_queue_without_blocking_the_gui() {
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
    let (incoming, events) = VoiceEvents::channel_with_capacity(local.clone(), 256);
    for _ in 0..MAX_DISCARDED_PER_POLL {
        assert!(
            incoming
                .queue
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
            .queue
            .try_send(ReceivedVoice::parse("peer", fresh, &gate, now).unwrap())
            .is_ok()
    );
    assert!(matches!(
        events.try_recv(),
        Err(standard_channel::TryRecvError::Empty)
    ));
    assert_eq!(events.try_recv().unwrap(), ("peer".into(), queued.packet));
}

pub(crate) fn replacing_or_stopping_a_connection_invalidates_already_received_frames() {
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

pub(crate) fn voice_envelopes_reject_legacy_frames_unknown_channels_and_wrong_routes() {
    let source = remote_route();
    let local = route(VoiceChannel::General, 22);
    let gate = PeerVoiceGate::new(source);
    let payload = packet();
    let queued = QueuedVoice {
        route: source,
        packet: payload.clone(),
    };
    let bytes = encode(&queued, local).unwrap();
    assert_eq!(&bytes[..6], b"CFVC\x01\x00");
    assert_eq!(&bytes[6..14], &11_u64.to_be_bytes());
    assert_eq!(&bytes[14..HEADER_BYTES], &22_u64.to_be_bytes());
    let received = ReceivedVoice::parse("peer", bytes.clone(), &gate, local).unwrap();
    assert_eq!(received.packet.as_ptr(), bytes[HEADER_BYTES..].as_ptr());
    assert!(ReceivedVoice::parse("peer", payload, &gate, local).is_none());
    for length in 0..HEADER_BYTES + 21 {
        assert!(ReceivedVoice::parse("peer", bytes.slice(..length), &gate, local).is_none());
    }
    for (index, replacement) in [(4, 2), (5, 255)] {
        let mut changed = bytes.to_vec();
        changed[index] = replacement;
        assert!(ReceivedVoice::parse("peer", changed.into(), &gate, local).is_none());
    }
    for epoch in [6..14, 14..22] {
        let mut changed = bytes.to_vec();
        changed[epoch].fill(0);
        assert!(ReceivedVoice::parse("peer", changed.into(), &gate, local).is_none());
    }
    assert!(
        ReceivedVoice::parse(
            "peer",
            bytes.clone(),
            &gate,
            route(VoiceChannel::General, 23)
        )
        .is_none()
    );
    let other = route(VoiceChannel::Games, 22);
    assert!(ReceivedVoice::parse("peer", bytes, &gate, other).is_none());
    assert!(encode(&queued, other).is_none());
}

fn received_for_delivery(local: VoiceRoute, gate: &PeerVoiceGate) -> ReceivedVoice {
    let bytes = encode(
        &QueuedVoice {
            route: remote_route(),
            packet: packet(),
        },
        local,
    )
    .unwrap();
    ReceivedVoice::parse("peer", bytes, gate, local).unwrap()
}

pub(crate) fn subscribed_voice_bypasses_an_unpolled_event_queue_and_returns_to_polling_on_drop() {
    let local = LocalVoiceRoute::new();
    local.select(Some(VoiceChannel::General));
    let gate = PeerVoiceGate::new(remote_route());
    let (delivery, events) = VoiceEvents::channel(local.clone());
    // A full fallback queue must not prevent current live playback.
    for _ in 0..128 {
        delivery.send(received_for_delivery(local.current(), &gate));
    }
    let (played, received) = standard_channel::channel();
    let subscription = events.subscribe(move |peer, packet| {
        played.send((peer, packet)).unwrap();
    });
    delivery.send(received_for_delivery(local.current(), &gate));
    assert_eq!(
        received.recv_timeout(Duration::from_secs(1)).unwrap(),
        ("peer".into(), packet())
    );
    assert!(matches!(
        events.try_recv(),
        Err(standard_channel::TryRecvError::Empty)
    ));
    drop(subscription);
    delivery.send(received_for_delivery(local.current(), &gate));
    assert_eq!(events.try_recv().unwrap(), ("peer".into(), packet()));
}

pub(crate) fn replacing_a_voice_subscription_survives_the_previous_lease_being_dropped() {
    let local = LocalVoiceRoute::new();
    local.select(Some(VoiceChannel::General));
    let gate = PeerVoiceGate::new(remote_route());
    let (delivery, events) = VoiceEvents::channel(local.clone());
    let first = events.subscribe(|_, _| panic!("Old destination was used"));
    let (played, received) = standard_channel::channel();
    let second = events.subscribe(move |_, packet| {
        played.send(packet).unwrap();
    });
    drop(first);
    delivery.send(received_for_delivery(local.current(), &gate));
    assert_eq!(
        received.recv_timeout(Duration::from_secs(1)).unwrap(),
        packet()
    );
    drop(second);
}

pub(crate) fn subscribed_playback_rechecks_listener_epochs_and_peer_lifetime() {
    let local = LocalVoiceRoute::new();
    local.select(Some(VoiceChannel::General));
    let gate = PeerVoiceGate::new(remote_route());
    let (delivery, events) = VoiceEvents::channel(local.clone());
    let (played, received) = standard_channel::channel();
    let _subscription = events.subscribe(move |_, packet| {
        played.send(packet).unwrap();
    });
    let old_listener = received_for_delivery(local.current(), &gate);
    local.select(Some(VoiceChannel::Games));
    local.select(Some(VoiceChannel::General));
    delivery.send(old_listener);
    let closed_peer = received_for_delivery(local.current(), &gate);
    gate.close();
    delivery.send(closed_peer);
    assert!(matches!(
        received.try_recv(),
        Err(standard_channel::TryRecvError::Empty)
    ));
    let fresh_gate = PeerVoiceGate::new(remote_route());
    delivery.send(received_for_delivery(local.current(), &fresh_gate));
    assert_eq!(
        received.recv_timeout(Duration::from_secs(1)).unwrap(),
        packet()
    );
}

pub(crate) fn leaving_voice_waits_for_an_in_progress_inbox_enqueue_before_playback_is_cleared() {
    let local = LocalVoiceRoute::new();
    local.select(Some(VoiceChannel::General));
    let gate = PeerVoiceGate::new(remote_route());
    let (delivery, events) = VoiceEvents::channel(local.clone());
    let (entered, entered_receiver) = standard_channel::channel();
    let (release, release_receiver) = standard_channel::channel();
    let release_receiver = Mutex::new(release_receiver);
    let _subscription = events.subscribe(move |_, _| {
        entered.send(()).unwrap();
        release_receiver
            .lock()
            .unwrap()
            .recv_timeout(Duration::from_secs(3))
            .unwrap();
    });
    let packet = received_for_delivery(local.current(), &gate);
    let producer = std::thread::spawn(move || delivery.send(packet));
    entered_receiver
        .recv_timeout(Duration::from_secs(1))
        .unwrap();
    let (finished, finished_receiver) = standard_channel::channel();
    let leave = std::thread::spawn(move || {
        local.select(None);
        finished.send(()).unwrap();
    });
    assert!(matches!(
        finished_receiver.recv_timeout(Duration::from_millis(30)),
        Err(standard_channel::RecvTimeoutError::Timeout)
    ));
    release.send(()).unwrap();
    finished_receiver
        .recv_timeout(Duration::from_secs(1))
        .unwrap();
    producer.join().unwrap();
    leave.join().unwrap();
}

pub(crate) fn detaching_output_waits_until_its_last_in_progress_delivery_finishes() {
    let local = LocalVoiceRoute::new();
    local.select(Some(VoiceChannel::General));
    let gate = PeerVoiceGate::new(remote_route());
    let (delivery, events) = VoiceEvents::channel(local.clone());
    let (entered, entered_receiver) = standard_channel::channel();
    let (release, release_receiver) = standard_channel::channel();
    let release_receiver = Mutex::new(release_receiver);
    let subscription = events.subscribe(move |_, _| {
        entered.send(()).unwrap();
        release_receiver
            .lock()
            .unwrap()
            .recv_timeout(Duration::from_secs(3))
            .unwrap();
    });
    let packet = received_for_delivery(local.current(), &gate);
    let producer = std::thread::spawn(move || delivery.send(packet));
    entered_receiver
        .recv_timeout(Duration::from_secs(1))
        .unwrap();
    let (finished, finished_receiver) = standard_channel::channel();
    let detach = std::thread::spawn(move || {
        drop(subscription);
        finished.send(()).unwrap();
    });
    assert!(matches!(
        finished_receiver.recv_timeout(Duration::from_millis(30)),
        Err(standard_channel::RecvTimeoutError::Timeout)
    ));
    release.send(()).unwrap();
    finished_receiver
        .recv_timeout(Duration::from_secs(1))
        .unwrap();
    producer.join().unwrap();
    detach.join().unwrap();
}
