use crate::call_states::{CallOutcome, CallSignal};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use bytes::Bytes;
use iroh::{Endpoint, EndpointAddr, SecretKey};
use std::{collections::HashSet, path::PathBuf, time::Duration};
use tokio::sync::mpsc;

use super::connections::{Handshake, establish_connection};
use super::protocol::{read_wire, write_wire};
use super::start_automatically_approved_fixture as start;
use super::*;

fn text_command(text: impl Into<String>) -> Command {
    Command::Text {
        text: text.into(),
        media: None,
        reply_to: None,
    }
}

#[test]
fn local_network_room_requires_admission_and_delivers_chat_and_voice_by_ip() {
    use crate::networking::mode::NetworkMode;
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join(format!("direct-room-{}", random_id()));
    for profile in ["host", "guest"] {
        std::fs::create_dir_all(root.join(profile).join("DataCampfire/Settings")).unwrap();
    }
    let host = super::start(
        root.join("host/DataCampfire/Settings"),
        "Host".into(),
        None,
        NetworkMode::LocalNetwork,
    );
    let Event::Ready {
        invite,
        own_id: host_id,
    } = event_matching(&host, |event| matches!(event, Event::Ready { .. }))
    else {
        unreachable!()
    };
    assert_eq!(invite.host.relay_urls().count(), 0);
    assert!(invite.host.ip_addrs().count() > 0);
    let guest = super::start(
        root.join("guest/DataCampfire/Settings"),
        "Guest".into(),
        Some(invite),
        NetworkMode::LocalNetwork,
    );
    let Event::AdmissionRequested { id, .. } = event_matching(&host, |event| {
        matches!(event, Event::AdmissionRequested { .. })
    }) else {
        unreachable!()
    };
    host.commands
        .blocking_send(Command::AdmissionDecision { id, allow: true })
        .unwrap();
    event_matching(
        &host,
        |event| matches!(event, Event::Members(members) if members.len() == 2),
    );
    event_matching(
        &guest,
        |event| matches!(event, Event::Members(members) if members.len() == 2),
    );
    host.commands
        .blocking_send(text_command("Прямое соединение"))
        .unwrap();
    event_matching(
        &guest,
        |event| matches!(event, Event::Message(message) if message.text == "Прямое соединение" && message.author == host_id),
    );
    let packet = crate::media::voice_codec::VoiceEncoder::new()
        .unwrap()
        .encode(
            crate::media::voice_codec::VoiceHeader {
                session: 100,
                sequence: 0,
            },
            &[0; crate::media::voice_codec::FRAME_SAMPLES],
        )
        .unwrap();
    host.audio.blocking_send(packet.clone()).unwrap();
    let (author, received) = guest
        .audio_events
        .recv_timeout(Duration::from_secs(5))
        .unwrap();
    assert_eq!(author, host_id);
    assert_eq!(received, packet);
    drop(guest);
    drop(host);
    std::thread::sleep(Duration::from_millis(100));
    assert!(root.starts_with(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target")));
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn live_room_nickname_updates_the_authenticated_member_and_new_messages() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join(format!("room-nickname-{}", random_id()));
    for profile in ["host", "guest"] {
        std::fs::create_dir_all(root.join(profile)).unwrap();
    }
    let host = start(root.join("host"), "Host".into(), None, true);
    let Event::Ready { invite, .. } =
        event_matching(&host, |event| matches!(event, Event::Ready { .. }))
    else {
        unreachable!()
    };
    let guest = start(root.join("guest"), "Guest".into(), Some(invite), true);
    let Event::Ready {
        own_id: guest_id, ..
    } = event_matching(&guest, |event| matches!(event, Event::Ready { .. }))
    else {
        unreachable!()
    };
    event_matching(
        &host,
        |event| matches!(event, Event::Members(members) if members.len() == 2),
    );
    guest
        .commands
        .blocking_send(Command::Presence(Presence {
            display_name: Some("  Игровой друг\n  ".into()),
            profile: crate::profile_presence::ProfilePresence {
                mode: crate::profile_presence::PresenceMode::Away,
                status: "Играю\n с друзьями 🔥".into(),
            },
            ..Default::default()
        }))
        .unwrap();
    let Event::Members(members) = event_matching(
        &host,
        |event| matches!(event, Event::Members(members) if members.iter().any(|member| member.address.id.to_string() == guest_id && member.name == "Игровой друг")),
    ) else {
        unreachable!()
    };
    assert!(members.iter().any(|member| member.name == "Host"));
    let profile = &members
        .iter()
        .find(|member| member.address.id.to_string() == guest_id)
        .unwrap()
        .presence
        .profile;
    assert_eq!(profile.mode, crate::profile_presence::PresenceMode::Away);
    assert_eq!(profile.status, "Играю с друзьями 🔥");
    guest
        .commands
        .blocking_send(text_command("После смены ника"))
        .unwrap();
    let Event::Message(message) = event_matching(
        &host,
        |event| matches!(event, Event::Message(message) if message.text == "После смены ника"),
    ) else {
        unreachable!()
    };
    assert_eq!(message.name, "Игровой друг");
    assert_eq!(message.author, guest_id);
    guest
        .commands
        .blocking_send(Command::Presence(Presence {
            display_name: Some("Guest".into()),
            ..Default::default()
        }))
        .unwrap();
    event_matching(
        &host,
        |event| matches!(event, Event::Members(members) if members.iter().any(|member| member.address.id.to_string() == guest_id && member.name == "Guest")),
    );
    drop(guest);
    drop(host);
    std::thread::sleep(Duration::from_millis(100));
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn room_display_names_bound_unicode_and_ignore_control_characters() {
    assert_eq!(normalized_display_name(" \r\n\t "), None);
    let name = normalized_display_name(&"ё\n".repeat(90)).unwrap();
    assert_eq!(name.chars().count(), 40);
    assert!(!name.chars().any(char::is_control));
    let presence: Presence = serde_json::from_str(r#"{"voice":true}"#).unwrap();
    assert!(presence.display_name.is_none());
    assert!(
        serde_json::to_value(Presence::default())
            .unwrap()
            .get("display_name")
            .is_none()
    );
}
#[test]
fn readable_member_address_preserves_room_wire_format() {
    let address = EndpointAddr::new(SecretKey::generate().public());
    let member = Member {
        structured_calls: true,
        name: "Test member".into(),
        address: address.clone(),
        presence: Presence::default(),
        contact: None,
    };
    let serialized = serde_json::to_value(member).unwrap();
    assert!(serialized.get("addr").is_some());
    assert!(serialized.get("address").is_none());
    let restored: Member = serde_json::from_value(serialized).unwrap();
    assert_eq!(restored.address, address);
    let mut legacy = serde_json::to_value(restored).unwrap();
    legacy.as_object_mut().unwrap().remove("structured_calls");
    let legacy: Member = serde_json::from_value(legacy).unwrap();
    assert!(!legacy.structured_calls);
}
#[test]
fn sticker_reaches_a_second_peer_without_installing_the_pack() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join(format!("sticker-room-test-{}", random_id()));
    let host_directory = root.join("host");
    let guest_directory = root.join("guest");
    std::fs::create_dir_all(&host_directory).unwrap();
    std::fs::create_dir_all(&guest_directory).unwrap();
    let host = start(host_directory, "Host".into(), None, true);
    let Event::Ready { invite, .. } =
        event_matching(&host, |event| matches!(event, Event::Ready { .. }))
    else {
        unreachable!()
    };
    let guest = start(guest_directory, "Guest".into(), Some(invite), true);
    event_matching(
        &host,
        |event| matches!(event, Event::Members(members) if members.len() == 2),
    );
    let png = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("assets/media/Stickers/Костёр/Огонёк с маршмеллоу.png");
    let sticker =
        crate::chat::media::ChatMedia::from_path(&png, crate::chat::media::MediaKind::Sticker)
            .unwrap();
    let fallback = sticker.fallback();
    host.commands
        .blocking_send(Command::Text {
            text: String::new(),
            media: Some(sticker.clone()),
            reply_to: None,
        })
        .unwrap();
    let Event::Message(received) = event_matching(
        &guest,
        |event| matches!(event, Event::Message(message) if message.text == fallback),
    ) else {
        unreachable!()
    };
    assert_eq!(received.media.as_ref(), Some(&sticker));
    let mut legacy = serde_json::to_value(received).unwrap();
    legacy.as_object_mut().unwrap().remove("media");
    let legacy = serde_json::from_value::<ChatMessage>(legacy).unwrap();
    assert_eq!(legacy.text, fallback);
    assert!(legacy.media.is_none());
}

#[test]
fn oversized_message_does_not_disconnect_room() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join(format!("oversized-message-test-{}", random_id()));
    let host_directory = root.join("host");
    let guest_directory = root.join("guest");
    std::fs::create_dir_all(&host_directory).unwrap();
    std::fs::create_dir_all(&guest_directory).unwrap();
    let host = start(host_directory, "Host".into(), None, true);
    let Event::Ready { invite, .. } =
        event_matching(&host, |event| matches!(event, Event::Ready { .. }))
    else {
        unreachable!()
    };
    let guest = start(guest_directory, "Guest".into(), Some(invite), true);
    event_matching(
        &guest,
        |event| matches!(event, Event::Members(members) if members.len() == 2),
    );
    event_matching(
        &host,
        |event| matches!(event, Event::Members(members) if members.len() == 2),
    );
    host.commands
        .blocking_send(text_command("x".repeat(16_385)))
        .unwrap();
    event_matching(
        &host,
        |event| matches!(event, Event::Status(status) if status.contains("Сообщение слишком длинное")),
    );
    guest
        .commands
        .blocking_send(text_command("still connected"))
        .unwrap();
    event_matching(
        &host,
        |event| matches!(event, Event::Message(message) if message.text == "still connected"),
    );
    host.commands
        .blocking_send(text_command("reply after rejection"))
        .unwrap();
    event_matching(
        &guest,
        |event| matches!(event, Event::Message(message) if message.text == "reply after rejection"),
    );
}

#[test]
fn a_reply_keeps_the_original_author_and_message_id_across_local_peers() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join(format!("reply-room-test-{}", random_id()));
    let host_directory = root.join("host");
    let guest_directory = root.join("guest");
    std::fs::create_dir_all(&host_directory).unwrap();
    std::fs::create_dir_all(&guest_directory).unwrap();
    let host = start(host_directory, "Одинаковый ник".into(), None, true);
    let Event::Ready { invite, .. } =
        event_matching(&host, |event| matches!(event, Event::Ready { .. }))
    else {
        unreachable!()
    };
    let guest = start(guest_directory, "Одинаковый ник".into(), Some(invite), true);
    event_matching(
        &host,
        |event| matches!(event, Event::Members(members) if members.len() == 2),
    );
    host.commands
        .blocking_send(text_command("Первое сообщение"))
        .unwrap();
    let Event::Message(original) = event_matching(
        &guest,
        |event| matches!(event, Event::Message(message) if message.text == "Первое сообщение"),
    ) else {
        unreachable!()
    };
    let reference = crate::chat::replies::ReplyReference::new(&original.author, &original.id);
    assert!(reference.is_valid());
    let original_json = serde_json::to_value(&original).unwrap();
    assert!(original_json.get("reply_to").is_none());
    assert!(
        serde_json::from_value::<ChatMessage>(original_json.clone())
            .unwrap()
            .reply_to
            .is_none()
    );
    let mut malformed = original_json;
    malformed["reply_to"] = serde_json::json!({"author": 7, "message_id": []});
    assert!(
        serde_json::from_value::<ChatMessage>(malformed)
            .unwrap()
            .reply_to
            .is_none()
    );
    guest
        .commands
        .blocking_send(Command::Text {
            text: "Ответ".into(),
            media: None,
            reply_to: Some(reference.clone()),
        })
        .unwrap();
    let Event::Message(reply) = event_matching(
        &host,
        |event| matches!(event, Event::Message(message) if message.text == "Ответ"),
    ) else {
        unreachable!()
    };
    assert_ne!(original.author, reply.author);
    assert_eq!(original.name, reply.name);
    assert!(!reference.points_to(&reply.author, &original.id));
    assert_eq!(reply.reply_to, Some(reference));
}
pub(super) fn event_matching(handle: &RoomHandle, predicate: impl Fn(&Event) -> bool) -> Event {
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    loop {
        assert!(
            std::time::Instant::now() < deadline,
            "Expected room event did not arrive"
        );
        if let Ok(event) = handle.events.recv_timeout(Duration::from_millis(200))
            && predicate(&event)
        {
            return event;
        }
    }
}
#[tokio::test]
async fn discarded_link_does_not_emit_room_events() {
    let host_key = SecretKey::generate();
    let host = loopback_endpoint_builder()
        .map(|builder| builder.secret_key(host_key.clone()))
        .unwrap()
        .alpns(vec![ALPN.to_vec()])
        .bind()
        .await
        .unwrap();
    let guest = loopback_endpoint_builder().unwrap().bind().await.unwrap();
    let hello = |endpoint: &Endpoint, name: &str| Handshake {
        member: Member {
            structured_calls: true,
            name: name.into(),
            address: endpoint.addr(),
            presence: Presence::default(),
            contact: None,
        },
    };
    let (events, mut incoming) = mpsc::channel(8);
    let host_addr = host.addr();
    let addresses: Vec<_> = host_addr.ip_addrs().collect();
    assert_eq!(addresses.len(), 1);
    assert!(addresses[0].ip().is_loopback());
    let host_hello = hello(&host, "Host");
    let directory = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join(format!("discarded-admission-{}", random_id()));
    std::fs::create_dir_all(directory.join("RoomAdmission")).unwrap();
    let invite = Invite::create(host.addr(), "l".repeat(43), &host_key).unwrap();
    crate::storage::save_json(
        &directory
            .join("RoomAdmission")
            .join(format!("{}.approved.json", invite.room_id())),
        &std::collections::BTreeSet::from([guest.id()]),
    )
    .unwrap();
    let admission = std::sync::Arc::new(
        super::admission::Admission::load(&directory, invite.clone(), host_key).unwrap(),
    );
    let handshake = tokio::spawn(async move {
        let connection = host.accept().await.unwrap().await.unwrap();
        establish_connection(connection, false, host_hello, events, admission)
            .await
            .unwrap();
    });
    let connection = guest.connect(host_addr, ALPN).await.unwrap();
    let (mut send_stream, mut receive_stream) = connection.open_bi().await.unwrap();
    let guest_hello = hello(&guest, "Guest");
    write_wire(
        &mut send_stream,
        &RoomMessage::SecureHello {
            invitation: Box::new(invite),
            member: guest_hello.member,
            permit: None,
            grant: None,
        },
    )
    .await
    .unwrap();
    assert!(matches!(
        read_wire(&mut receive_stream).await.unwrap(),
        RoomMessage::SecureHello { .. }
    ));
    let Some(InternalRoomEvent::Connected { accepted, .. }) = incoming.recv().await else {
        panic!("Expected a pending connection");
    };
    write_wire(
        &mut send_stream,
        &RoomMessage::Presence(Presence::default()),
    )
    .await
    .unwrap();
    // This is what the roster does with a second link for an already active key.
    drop(accepted);
    handshake.await.unwrap();
    assert!(
        tokio::time::timeout(Duration::from_secs(2), incoming.recv())
            .await
            .unwrap()
            .is_none()
    );
}
#[test]
fn concurrent_guest_with_same_key_uses_one_roster_entry() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join(format!("room-rejoin-test-{}", random_id()));
    let host_settings = root.join("host");
    let guest_settings = root.join("guest");
    std::fs::create_dir_all(&host_settings).unwrap();
    std::fs::create_dir_all(&guest_settings).unwrap();
    let host = start(host_settings, "Host".into(), None, true);
    let Event::Ready { invite, .. } =
        event_matching(&host, |event| matches!(event, Event::Ready { .. }))
    else {
        unreachable!()
    };
    let first = start(
        guest_settings.clone(),
        "First guest".into(),
        Some(invite.clone()),
        true,
    );
    let Event::Ready { own_id, .. } =
        event_matching(&first, |event| matches!(event, Event::Ready { .. }))
    else {
        unreachable!()
    };
    event_matching(
        &host,
        |event| matches!(event, Event::Members(members) if members.len() == 2),
    );
    let reconnecting = start(guest_settings, "Returning guest".into(), Some(invite), true);
    let Event::Ready {
        own_id: rejoining_id,
        ..
    } = event_matching(&reconnecting, |event| matches!(event, Event::Ready { .. }))
    else {
        unreachable!()
    };
    assert_eq!(rejoining_id, own_id);
    first
        .commands
        .blocking_send(text_command("first link"))
        .unwrap();
    event_matching(&host, |event| match event {
        Event::Message(message) => message.author == own_id && message.text == "first link",
        Event::Members(members) => {
            assert!(members.len() <= 2, "A duplicate guest appeared");
            false
        }
        _ => false,
    });
    drop(first);
    event_matching(&host, |event| {
        let Event::Members(members) = event else {
            return false;
        };
        assert!(
            members.len() <= 2,
            "A duplicate guest appeared during reconnect"
        );
        members.iter().any(|member| {
            member.address.id.to_string() == own_id && member.name == "Returning guest"
        })
    });
    host.commands
        .blocking_send(text_command("host sees returning link"))
        .unwrap();
    event_matching(
        &reconnecting,
        |event| matches!(event, Event::Message(message) if message.text == "host sees returning link"),
    );
    reconnecting
        .commands
        .blocking_send(text_command("returning link"))
        .unwrap();
    event_matching(
        &host,
        |event| matches!(event, Event::Message(message) if message.author == own_id && message.text == "returning link"),
    );
}
#[test]
fn room_friend_requests_presence_and_ringing() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join(format!("room-social-test-{}", random_id()));
    let alice_directory = root.join("a");
    let bob_directory = root.join("b");
    std::fs::create_dir_all(&alice_directory).unwrap();
    std::fs::create_dir_all(&bob_directory).unwrap();
    let alice = start(alice_directory, "Alice".into(), None, true);
    let Event::Ready {
        invite,
        own_id: alice_id,
    } = event_matching(&alice, |event| matches!(event, Event::Ready { .. }))
    else {
        unreachable!()
    };
    let bob = start(bob_directory, "Bob".into(), Some(invite), true);
    let Event::Ready { own_id: bob_id, .. } =
        event_matching(&bob, |event| matches!(event, Event::Ready { .. }))
    else {
        unreachable!()
    };
    event_matching(
        &alice,
        |event| matches!(event,Event::Members(members)if members.len()==2),
    );
    event_matching(
        &bob,
        |event| matches!(event,Event::Members(members)if members.len()==2),
    );
    let alice_contact = EndpointAddr::new(alice_id.parse().unwrap());
    let bob_contact = EndpointAddr::new(bob_id.parse().unwrap());
    alice
        .commands
        .blocking_send(Command::Contact(alice_contact.clone()))
        .unwrap();
    bob.commands
        .blocking_send(Command::Contact(bob_contact.clone()))
        .unwrap();
    event_matching(
        &alice,
        |event| matches!(event,Event::Members(members)if members.iter().any(|member|member.address.id.to_string()==bob_id&&member.contact.is_some())),
    );
    event_matching(
        &bob,
        |event| matches!(event,Event::Members(members)if members.iter().any(|member|member.address.id.to_string()==alice_id&&member.contact.is_some())),
    );
    let token = "a".repeat(43);
    alice
        .commands
        .blocking_send(Command::FriendRequest {
            peer: bob_id.clone(),
            profile: crate::networking::contacts::Friend {
                name: "Spoofed name".into(),
                address: alice_contact,
                room_peer: "spoof".into(),
                token: token.clone(),
            },
        })
        .unwrap();
    let Event::FriendRequest { peer, profile } =
        event_matching(&bob, |event| matches!(event, Event::FriendRequest { .. }))
    else {
        unreachable!()
    };
    assert_eq!(peer, alice_id);
    assert_eq!(profile.name, "Alice");
    assert_eq!(profile.room_peer, alice_id);
    bob.commands
        .blocking_send(Command::FriendAccepted {
            peer: alice_id.clone(),
            request_token: token.clone(),
            profile: crate::networking::contacts::Friend {
                name: "Spoofed".into(),
                address: bob_contact,
                room_peer: "spoof".into(),
                token: profile.token,
            },
        })
        .unwrap();
    let Event::FriendAccepted {
        peer,
        request_token,
        profile,
    } = event_matching(&alice, |event| {
        matches!(event, Event::FriendAccepted { .. })
    })
    else {
        unreachable!()
    };
    assert_eq!(peer, bob_id);
    assert_eq!(profile.name, "Bob");
    assert_eq!(profile.token, token);
    assert_eq!(request_token, token);
    alice
        .commands
        .blocking_send(Command::FriendCancelled {
            peer: bob_id.clone(),
            request_token: token.clone(),
        })
        .unwrap();
    let Event::FriendCancelled {
        peer,
        request_token,
    } = event_matching(&bob, |event| matches!(event, Event::FriendCancelled { .. }))
    else {
        unreachable!()
    };
    assert_eq!(peer, alice_id);
    assert_eq!(request_token, token);
    bob.commands
        .blocking_send(Command::FriendDeclined {
            peer: alice_id.clone(),
            request_token: token.clone(),
        })
        .unwrap();
    let Event::FriendDeclined {
        peer,
        request_token,
    } = event_matching(&alice, |event| {
        matches!(event, Event::FriendDeclined { .. })
    })
    else {
        unreachable!()
    };
    assert_eq!(peer, bob_id);
    assert_eq!(request_token, token);
    alice
        .commands
        .blocking_send(Command::FriendDecisionAck {
            peer: bob_id.clone(),
            request_token: token.clone(),
        })
        .unwrap();
    let Event::FriendDecisionAck {
        peer,
        request_token,
    } = event_matching(&bob, |event| {
        matches!(event, Event::FriendDecisionAck { .. })
    })
    else {
        unreachable!()
    };
    assert_eq!(peer, alice_id);
    assert_eq!(request_token, token);
    alice
        .commands
        .blocking_send(Command::Ring {
            call_id: random_id(),
        })
        .unwrap();
    let Event::Ring { name, call_id, .. } =
        event_matching(&bob, |event| matches!(event, Event::Ring { .. }))
    else {
        unreachable!()
    };
    assert_eq!(name, "Alice");
    let call_id = call_id.unwrap();
    let Event::OutgoingRoomCall {
        targets,
        call_id: outgoing_id,
    } = event_matching(&alice, |event| {
        matches!(event, Event::OutgoingRoomCall { .. })
    })
    else {
        unreachable!()
    };
    assert_eq!(outgoing_id, call_id);
    assert_eq!(targets.len(), 1);
    assert!(targets[0].structured_calls);
    bob.commands
        .blocking_send(Command::CallSignal {
            peer: alice_id.clone(),
            signal: CallSignal {
                call_id: call_id.clone(),
                outcome: CallOutcome::Declined,
            },
        })
        .unwrap();
    let Event::CallAnswered { peer, signal } =
        event_matching(&alice, |event| matches!(event, Event::CallAnswered { .. }))
    else {
        unreachable!()
    };
    assert_eq!(peer, bob_id);
    assert_eq!(signal.call_id, call_id);
    assert_eq!(signal.outcome, CallOutcome::Declined);
    bob.commands
        .blocking_send(Command::Presence(Presence {
            voice: true,
            sharing: true,
            system_audio: true,
            ..Default::default()
        }))
        .unwrap();
    event_matching(
        &alice,
        |event| matches!(event,Event::Members(members)if members.iter().any(|member|member.address.id.to_string()==bob_id&&member.presence.voice&&member.presence.sharing&&member.presence.system_audio)),
    );
}
#[test]
fn room_identity_persists_across_rejoins_and_is_independent_of_nickname() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join(format!("room-identity-test-{}", random_id()));
    let host_settings = root.join("host");
    let guest_settings = root.join("guest");
    let fresh_settings = root.join("fresh");
    for settings in [&host_settings, &guest_settings, &fresh_settings] {
        std::fs::create_dir_all(settings).unwrap();
    }
    let host = start(host_settings, "Host".into(), None, true);
    let Event::Ready { invite, .. } =
        event_matching(&host, |event| matches!(event, Event::Ready { .. }))
    else {
        unreachable!()
    };
    let guest = start(
        guest_settings.clone(),
        "Guest".into(),
        Some(invite.clone()),
        true,
    );
    let Event::Ready { own_id, .. } =
        event_matching(&guest, |event| matches!(event, Event::Ready { .. }))
    else {
        unreachable!()
    };
    event_matching(
        &host,
        |event| matches!(event, Event::Members(members) if members.len() == 2),
    );
    let Event::ConnectionStatus(status) = event_matching(&host, |event| {
        matches!(event, Event::ConnectionStatus(status)
                if status.get(&own_id).is_some_and(|status| status.route == crate::networking::connection_status::Route::Direct))
    }) else {
        unreachable!()
    };
    assert!(status[&own_id].round_trip.is_some());
    drop(guest);
    event_matching(
        &host,
        |event| matches!(event, Event::Members(members) if members.len() == 1),
    );
    event_matching(
        &host,
        |event| matches!(event, Event::ConnectionStatus(status) if status.is_empty()),
    );
    let rejoined = start(guest_settings, "Renamed".into(), Some(invite), true);
    let Event::Ready {
        own_id: rejoined_id,
        ..
    } = event_matching(&rejoined, |event| matches!(event, Event::Ready { .. }))
    else {
        unreachable!()
    };
    assert_eq!(rejoined_id, own_id);
    let Event::Members(members) = event_matching(
        &host,
        |event| matches!(event, Event::Members(members) if members.len() == 2),
    ) else {
        unreachable!()
    };
    assert_eq!(
        members
            .iter()
            .filter(|member| member.address.id.to_string() == rejoined_id)
            .count(),
        1
    );
    assert!(members.iter().any(|member| {
        member.address.id.to_string() == rejoined_id && member.name == "Renamed"
    }));
    let fresh = start(fresh_settings, "Renamed".into(), None, true);
    let Event::Ready {
        own_id: fresh_id, ..
    } = event_matching(&fresh, |event| matches!(event, Event::Ready { .. }))
    else {
        unreachable!()
    };
    assert_ne!(fresh_id, rejoined_id);
}
#[test]
fn eleven_peers_form_mesh_and_exchange_messages() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join(format!("mesh-test-{}", random_id()));
    let directory = |index: usize| {
        let path = root.join(index.to_string());
        std::fs::create_dir_all(&path).unwrap();
        path
    };
    let host = start(directory(0), "Peer 0".into(), None, true);
    let invite = loop {
        match host.events.recv_timeout(Duration::from_secs(15)).unwrap() {
            Event::Ready { invite, .. } => break invite,
            Event::Status(error) if error.starts_with("Ошибка") => panic!("{error}"),
            _ => {}
        }
    };
    assert_eq!(
        Invite::parse(&invite.encode().unwrap()).unwrap().room_id(),
        invite.room_id()
    );
    let mut handles = vec![host];
    for index in 1..11 {
        handles.push(start(
            directory(index),
            format!("Peer {index}"),
            Some(invite.clone()),
            true,
        ));
    }
    let mut counts = vec![1; handles.len()];
    let deadline = std::time::Instant::now() + Duration::from_secs(35);
    while counts.iter().any(|&member_count| member_count != 11) {
        for (peer_index, handle) in handles.iter().enumerate() {
            while let Ok(event) = handle.events.try_recv() {
                match event {
                    Event::Members(members) => counts[peer_index] = members.len(),
                    Event::Status(status) => eprintln!("peer {peer_index}: {status}"),
                    _ => {}
                }
            }
        }
        assert!(
            std::time::Instant::now() < deadline,
            "Mesh did not converge: {counts:?}"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    for (peer_index, handle) in handles.iter().enumerate() {
        handle
            .commands
            .blocking_send(text_command(format!("hello-{peer_index}")))
            .unwrap();
    }
    let mut messages = vec![HashSet::new(); handles.len()];
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while messages.iter().any(|set| set.len() != 11) {
        for (peer_index, handle) in handles.iter().enumerate() {
            while let Ok(event) = handle.events.try_recv() {
                if let Event::Message(message) = event {
                    messages[peer_index].insert(message.text);
                }
            }
        }
        assert!(
            std::time::Instant::now() < deadline,
            "Missing messages: {:?}",
            messages
                .iter()
                .map(|message_set| message_set.len())
                .collect::<Vec<_>>()
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    let packet = crate::media::voice_codec::VoiceEncoder::new()
        .unwrap()
        .encode(
            crate::media::voice_codec::VoiceHeader {
                session: 42,
                sequence: 0,
            },
            &[0; crate::media::voice_codec::FRAME_SAMPLES],
        )
        .unwrap();
    handles[0].audio.blocking_send(packet.clone()).unwrap();
    for handle in handles.iter().skip(1) {
        let (_, received) = handle
            .audio_events
            .recv_timeout(Duration::from_secs(5))
            .unwrap();
        assert_eq!(received, packet);
    }
    let payload: Vec<u8> = (0..2 * 1024 * 1024)
        .map(|peer_index| (peer_index % 251) as u8)
        .collect();
    let original = root.join("test attachment.bin");
    std::fs::write(&original, &payload).unwrap();
    handles[0]
        .commands
        .blocking_send(Command::Offer(original.clone()))
        .unwrap();
    let (author, attachment) = loop {
        match handles[1]
            .events
            .recv_timeout(Duration::from_secs(10))
            .unwrap()
        {
            Event::Message(message) if message.attachment.is_some() => {
                break (message.author, message.attachment.unwrap());
            }
            Event::Status(status) => eprintln!("file: {status}"),
            _ => {}
        }
    };
    std::fs::write(original, b"changed after offer").unwrap();
    handles[1]
        .commands
        .blocking_send(Command::Download {
            peer: author,
            attachment: attachment.clone(),
        })
        .unwrap();
    let mut transfer: Option<std::sync::Arc<crate::networking::files::progress::TransferProgress>> =
        None;
    loop {
        match handles[1]
            .events
            .recv_timeout(Duration::from_secs(15))
            .unwrap()
        {
            Event::FileSaved { path, .. } => {
                assert_eq!(std::fs::read(path).unwrap(), payload);
                let snapshot = transfer.as_ref().unwrap().snapshot();
                assert_eq!(
                    snapshot.phase,
                    crate::networking::files::progress::TransferPhase::Complete
                );
                assert_eq!(snapshot.received, payload.len() as u64);
                break;
            }
            Event::DownloadStarted { progress, .. } => transfer = Some(progress),
            Event::Status(status) if status.starts_with("Ошибка скачивания") => {
                panic!("{status}")
            }
            _ => {}
        }
    }
    handles[1]
        .commands
        .blocking_send(Command::VerifyFile(attachment.clone()))
        .unwrap();
    loop {
        if let Event::FileVerified { id, result } = handles[1]
            .events
            .recv_timeout(Duration::from_secs(10))
            .unwrap()
        {
            assert_eq!(id, attachment.id);
            assert!(result.is_ok(), "{result:?}");
            break;
        }
    }
    let host_id = invite.host.id.to_string();
    handles[1]
        .commands
        .blocking_send(Command::Watch {
            peer: host_id,
            enabled: true,
        })
        .unwrap();
    // Video transport: 4K metadata, ordered GOPs and sixty paced packets.
    let keyframe = crate::media::video::EncodedVideoPacket {
        session: 1,
        sequence: 0,
        timestamp: 0,
        width: 3840,
        height: 2160,
        keyframe: true,
        payload: Bytes::from_static(&[0, 0, 0, 1, 0x65, 1, 2]),
    }
    .pack()
    .unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    loop {
        handles[0].screen.blocking_send(keyframe.clone()).unwrap();
        if let Ok((_, packet)) = handles[1]
            .screen_events
            .recv_timeout(Duration::from_millis(100))
        {
            assert_eq!(packet, keyframe);
            break;
        }
        assert!(std::time::Instant::now() < deadline, "No keyframe received");
    }
    let mut received_video = 0;
    for sequence in 1..=60u64 {
        let frame = crate::media::video::EncodedVideoPacket {
            session: 1,
            sequence,
            timestamp: sequence * 1_000_000 / 60,
            width: 3840,
            height: 2160,
            keyframe: false,
            payload: Bytes::from_static(&[0, 0, 0, 1, 0x41, 3, 4]),
        }
        .pack()
        .unwrap();
        handles[0].screen.blocking_send(frame.clone()).unwrap();
        let (_, received) = handles[1]
            .screen_events
            .recv_timeout(Duration::from_secs(2))
            .unwrap();
        assert_eq!(received, frame);
        received_video += 1;
        std::thread::sleep(Duration::from_millis(16));
    }
    assert_eq!(received_video, 60);
    let mut sound = vec![0; 980];
    sound[..4].copy_from_slice(b"CFA2");
    let sound = Bytes::from(sound);
    handles[0]
        .system_audio
        .blocking_send(sound.clone())
        .unwrap();
    let (_, received) = handles[1]
        .system_audio_events
        .recv_timeout(Duration::from_secs(3))
        .unwrap();
    assert_eq!(received, sound);
    assert!(
        handles[2]
            .system_audio_events
            .recv_timeout(Duration::from_millis(150))
            .is_err(),
        "Audio leaked to a participant who is not watching"
    );
    let mut bad_invite = invite;
    bad_invite.secret = URL_SAFE_NO_PAD.encode(rand::random::<[u8; 32]>());
    let stranger = start(directory(99), "Wrong invite".into(), Some(bad_invite), true);
    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    while std::time::Instant::now() < deadline {
        while let Ok(event) = stranger.events.try_recv() {
            if let Event::Members(members) = event {
                assert_eq!(members.len(), 1);
            }
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    drop(stranger);
    // The original host can leave; existing direct links must keep working.
    drop(handles.remove(0));
    handles[0]
        .commands
        .blocking_send(text_command("host-left"))
        .unwrap();
    let mut received = vec![false; handles.len()];
    let deadline = std::time::Instant::now() + Duration::from_secs(8);
    while received.iter().any(|got| !got) {
        for (peer_index, handle) in handles.iter().enumerate() {
            while let Ok(event) = handle.events.try_recv() {
                if let Event::Message(message) = event
                    && message.text == "host-left"
                {
                    received[peer_index] = true;
                }
            }
        }
        assert!(
            std::time::Instant::now() < deadline,
            "Chat stopped after host left"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}
