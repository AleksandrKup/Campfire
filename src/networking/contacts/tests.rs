use crate::call_states::{CallOutcome, CallSignal};
use iroh::{EndpointAddr, SecretKey};
use serde::Deserialize;
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

use super::*;
#[test]
fn call_metadata_preserves_legacy_contact_messages() {
    #[derive(Deserialize)]
    struct LegacyRequest {
        token: String,
        body: ContactMessage,
    }
    let request = ContactRequest {
        token: "test-token".into(),
        body: ContactMessage::Answer(false),
        call_signal: Some(CallSignal {
            call_id: crate::networking::room::random_id(),
            outcome: CallOutcome::Busy,
        }),
        presence: ProfilePresence::default(),
    };
    let legacy: LegacyRequest =
        serde_json::from_slice(&serde_json::to_vec(&request).unwrap()).unwrap();
    assert_eq!(legacy.token, "test-token");
    assert!(matches!(legacy.body, ContactMessage::Answer(false)));
    let request = ContactRequest {
        token: "test-token".into(),
        body: ContactMessage::Ping,
        call_signal: None,
        presence: ProfilePresence::default(),
    };
    assert!(
        serde_json::to_value(request)
            .unwrap()
            .get("call_signal")
            .is_none()
    );
    let unknown: CallSignal = serde_json::from_value(
        serde_json::json!({"call_id":crate::networking::room::random_id(),"outcome":"FutureState"}),
    )
    .unwrap();
    assert!(!unknown.is_valid());
}
#[test]
fn readable_address_name_preserves_contact_wire_format() {
    let address = EndpointAddr::new(SecretKey::generate().public());
    let friend = Friend {
        name: "Test friend".into(),
        address: address.clone(),
        room_peer: "test-peer".into(),
        token: "x".repeat(43),
    };
    let serialized = serde_json::to_value(&friend).unwrap();
    assert!(serialized.get("addr").is_some());
    assert!(serialized.get("address").is_none());
    let restored: Friend = serde_json::from_value(serialized).unwrap();
    assert_eq!(restored.address, address);
    let reply = ContactReply {
        structured_calls: true,
        name: "Test reply".into(),
        address: address.clone(),
        presence: ProfilePresence::default(),
        direct_receipt: None,
        avatar_digest: None,
    };
    let serialized = serde_json::to_value(reply).unwrap();
    assert!(serialized.get("addr").is_some());
    let restored: ContactReply = serde_json::from_value(serialized).unwrap();
    assert_eq!(restored.address, address);
}
pub(super) fn matching_event(service: &Service, predicate: impl Fn(&Event) -> bool) -> Event {
    let deadline = Instant::now() + Duration::from_secs(6);
    while Instant::now() < deadline {
        if let Ok(event) = service.events.recv_timeout(Duration::from_millis(100))
            && predicate(&event)
        {
            return event;
        }
    }
    panic!("Expected contact event did not arrive");
}
pub(super) fn ready(service: &Service) -> EndpointAddr {
    loop {
        if let Event::Ready(address) = service
            .events
            .recv_timeout(Duration::from_secs(10))
            .unwrap()
        {
            return address;
        }
    }
}
#[test]
fn removing_a_friend_revokes_the_saved_token_and_stops_presence_updates() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join(format!(
            "contact-removal-test-{}",
            crate::networking::room::random_id()
        ));
    std::fs::create_dir_all(&root).unwrap();
    let service = start(root, "Receiver".into(), vec![], true);
    let address = ready(&service);
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(async {
        let endpoint = crate::networking::room::loopback_endpoint_builder()
            .unwrap()
            .bind()
            .await
            .unwrap();
        let recipient = Friend {
            name: "Receiver".into(),
            address,
            room_peer: "receiver-room".into(),
            token: "old-token".into(),
        };
        service
            .commands
            .send(Command::Friends(vec![Friend {
                name: "Sender".into(),
                address: endpoint.addr(),
                room_peer: "sender-room".into(),
                token: recipient.token.clone(),
            }]))
            .await
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if exchange_contact_message(&endpoint, &recipient, ContactMessage::Ping)
                .await
                .is_ok()
            {
                break;
            }
            assert!(Instant::now() < deadline, "Friend list was not applied");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        matching_event(&service, |event| {
            matches!(event, Event::Online { online: true, .. })
        });
        service
            .commands
            .send(Command::Friends(vec![]))
            .await
            .unwrap();
        // Wait for the command to be processed, rather than assuming its enqueue is an acknowledgement.
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if exchange_contact_message(&endpoint, &recipient, ContactMessage::Ping)
                .await
                .is_err()
            {
                break;
            }
            assert!(Instant::now() < deadline, "Removed key remained authorized");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        while service.events.try_recv().is_ok() {}
        let creator = SecretKey::generate();
        let invite = crate::networking::room::Invite::create(
            creator.public().into(),
            "x".repeat(43),
            &creator,
        )
        .unwrap();
        assert!(
            exchange_contact_message(&endpoint, &recipient, ContactMessage::Call(invite))
                .await
                .is_err()
        );
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(!service.events.try_iter().any(|event| matches!(
            event,
            Event::Call { .. } | Event::Online { online: true, .. }
        )));
        endpoint.close().await;
    });
}
#[test]
fn friends_presence_is_authenticated_and_survives_outside_rooms() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join(format!(
            "contact-test-{}",
            crate::networking::room::random_id()
        ));
    let alice_directory = root.join("a");
    let bob_directory = root.join("b");
    std::fs::create_dir_all(&alice_directory).unwrap();
    std::fs::create_dir_all(&bob_directory).unwrap();
    let alice = start(alice_directory, "Alice".into(), vec![], true);
    let bob = start(bob_directory, "Bob".into(), vec![], true);
    let alice_address = ready(&alice);
    let bob_address = ready(&bob);
    let token = base64::Engine::encode(
        &base64::engine::general_purpose::URL_SAFE_NO_PAD,
        rand::random::<[u8; 32]>(),
    );
    alice
        .commands
        .blocking_send(Command::Friends(vec![Friend {
            name: "Bob".into(),
            address: bob_address.clone(),
            room_peer: "room-b".into(),
            token: token.clone(),
        }]))
        .unwrap();
    bob.commands
        .blocking_send(Command::Friends(vec![Friend {
            name: "Alice".into(),
            address: alice_address,
            room_peer: "room-a".into(),
            token,
        }]))
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(6);
    let mut connected = false;
    while Instant::now() < deadline {
        if let Ok(Event::Online { online: true, .. }) =
            alice.events.recv_timeout(Duration::from_millis(200))
        {
            connected = true;
            break;
        }
    }
    assert!(connected);
    for mode in [
        crate::profile_presence::PresenceMode::Away,
        crate::profile_presence::PresenceMode::DoNotDisturb,
        crate::profile_presence::PresenceMode::Online,
        crate::profile_presence::PresenceMode::Invisible,
    ] {
        let presence = ProfilePresence {
            mode,
            status: format!("Проверка {mode:?}"),
            activity: Some("Synthetic game".into()),
        };
        let expected = presence.for_contacts();
        alice
            .commands
            .blocking_send(Command::Profile(Profile {
                name: "Alice".into(),
                presence,
                avatar: None,
            }))
            .unwrap();
        let event = matching_event(&bob, |event| {
            matches!(event, Event::Online { online: true, presence, .. }
            if presence == &expected)
        });
        if let Event::Online {
            online, presence, ..
        } = event
        {
            assert_eq!(
                presence.visible_to_friends(online),
                mode != crate::profile_presence::PresenceMode::Invisible
            );
            if mode == crate::profile_presence::PresenceMode::Invisible {
                assert!(presence.status.is_empty());
            }
        }
    }
    let room_creator = SecretKey::generate();
    let invite = crate::networking::room::Invite::create(
        room_creator.public().into(),
        "x".repeat(43),
        &room_creator,
    )
    .unwrap();
    alice
        .commands
        .blocking_send(Command::Call {
            channel: crate::voice_channels::VoiceChannel::General,
            friend: bob_address.id.to_string(),
            invite: invite.clone(),
            call_id: None,
        })
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(6);
    let mut rang = false;
    while Instant::now() < deadline {
        if let Ok(Event::Call { name, .. }) = bob.events.recv_timeout(Duration::from_millis(200)) {
            assert_eq!(name, "Alice");
            rang = true;
            break;
        }
    }
    assert!(rang);
    for (index, outcome) in [
        CallOutcome::Accepted,
        CallOutcome::Declined,
        CallOutcome::Busy,
        CallOutcome::Expired,
        CallOutcome::Cancelled,
    ]
    .into_iter()
    .enumerate()
    {
        let channel = crate::voice_channels::VoiceChannel::ALL[index % 3];
        let call_id = crate::networking::room::random_id();
        alice
            .commands
            .blocking_send(Command::Call {
                channel,
                friend: bob_address.id.to_string(),
                invite: invite.clone(),
                call_id: Some(call_id.clone()),
            })
            .unwrap();
        let Event::Call {
            id: caller,
            call_id: Some(received_id),
            channel: received_channel,
            ..
        } = matching_event(&bob, |event| {
            matches!(
                event,
                Event::Call {
                    call_id: Some(_),
                    ..
                }
            )
        })
        else {
            unreachable!()
        };
        assert_eq!(received_id, call_id);
        assert_eq!(received_channel, channel);
        let Event::CallDelivered {
            call_id: delivered_id,
            structured,
            ..
        } = matching_event(&alice, |event| matches!(event, Event::CallDelivered { .. }))
        else {
            unreachable!()
        };
        assert!(structured);
        assert_eq!(delivered_id, call_id);
        bob.commands
            .blocking_send(Command::Answer {
                friend: caller,
                accepted: outcome == CallOutcome::Accepted,
                signal: Some(CallSignal {
                    call_id: call_id.clone(),
                    outcome,
                }),
            })
            .unwrap();
        let Event::Answer {
            signal: Some(signal),
            accepted,
            ..
        } = matching_event(&alice, |event| matches!(event, Event::Answer { .. }))
        else {
            unreachable!()
        };
        assert_eq!(signal.call_id, call_id);
        assert_eq!(signal.outcome, outcome);
        assert_eq!(accepted, outcome == CallOutcome::Accepted);
    }
    drop(bob);
    let deadline = Instant::now() + Duration::from_secs(6);
    let mut offline = false;
    while Instant::now() < deadline {
        if let Ok(Event::Online { online: false, .. }) =
            alice.events.recv_timeout(Duration::from_millis(200))
        {
            offline = true;
            break;
        }
    }
    assert!(offline);
}
