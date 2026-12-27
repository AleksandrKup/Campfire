use super::*;
use campfire_application::room::notice::Notice;
fn fixture() -> (PathBuf, SecretKey, Invite, SharedPins, MessageKey) {
    let directory = crate::storage::initialize()
        .unwrap()
        .settings
        .join("Diagnostics")
        .join(format!("shared-pins-{}", super::super::random_id()));
    let creator = SecretKey::generate();
    let invite = Invite::create(creator.public().into(), "x".repeat(43), &creator).unwrap();
    let pins = SharedPins::load(&directory, &invite).unwrap();
    let key = serde_json::from_value(serde_json::json!({"author":SecretKey::generate().public().to_string(),"id":"fixture-message"})).unwrap();
    (directory, creator, invite, pins, key)
}

pub(crate) fn removal_survives_restart_and_rejects_a_replayed_pin() {
    let (directory, creator, invite, mut pins, key) = fixture();
    assert!(!directory.exists());
    let pinned = pins.set(&creator, key.clone(), true).unwrap();
    assert_eq!(pins.set(&creator, key.clone(), true).unwrap(), pinned);
    let removed = pins.set(&creator, key.clone(), false).unwrap();
    assert_eq!(removed.generation, 2);
    let mut reloaded = SharedPins::load(&directory, &invite).unwrap();
    assert!(!reloaded.apply(pinned).unwrap());
    assert_eq!(reloaded.all(), vec![removed]);
    let restored = reloaded.set(&creator, key, true).unwrap();
    assert_eq!(restored.generation, 3);
    assert!(restored.pinned);
    std::fs::remove_dir_all(directory).unwrap();
}

pub(crate) fn signature_covers_room_author_message_state_generation_and_creator() {
    let (directory, creator, invite, mut pins, key) = fixture();
    assert!(pins.set(&SecretKey::generate(), key.clone(), true).is_err());
    assert!(!directory.exists());
    let pin = pins.set(&creator, key, true).unwrap();
    for field in [
        "room",
        "authority",
        "key",
        "author",
        "generation",
        "pinned",
        "issued_at",
        "version",
    ] {
        let mut altered = serde_json::to_value(&pin).unwrap();
        match field {
            "room" => altered[field] = "0".repeat(64).into(),
            "authority" => {
                altered[field] = serde_json::to_value(SecretKey::generate().public()).unwrap()
            }
            "key" => altered[field]["id"] = "different-message".into(),
            "author" => {
                altered["key"]["author"] = SecretKey::generate().public().to_string().into()
            }
            "generation" => altered[field] = 99.into(),
            "pinned" => altered[field] = false.into(),
            "issued_at" => altered[field] = (pin.issued_at - 1).into(),
            "version" => altered[field] = 2.into(),
            _ => unreachable!(),
        }
        assert!(
            serde_json::from_value::<SharedPin>(altered)
                .unwrap()
                .verify(&invite)
                .is_err(),
            "{field}"
        );
    }
    let mut conflict = pin;
    conflict.pinned = false;
    conflict.signature = URL_SAFE_NO_PAD.encode(creator.sign(&conflict.signed_bytes()).to_bytes());
    assert!(pins.apply(conflict).is_err());
    assert!(pins.all()[0].pinned);
    std::fs::remove_dir_all(directory).unwrap();
}

pub(crate) fn corrupt_or_newer_pin_files_stop_loading_without_overwriting_data() {
    let (directory, creator, invite, mut pins, key) = fixture();
    pins.set(&creator, key, true).unwrap();
    for bytes in [b"broken".as_slice(), br#"{"version":99,"decisions":[]}"#] {
        std::fs::write(&pins.path, bytes).unwrap();
        assert!(SharedPins::load(&directory, &invite).is_err());
        assert_eq!(std::fs::read(&pins.path).unwrap(), bytes);
    }
    std::fs::remove_dir_all(directory).unwrap();
}

pub(crate) fn real_quic_shares_pins_with_late_joiners_and_rejects_changes_from_a_guest() {
    use crate::room::{self, Command, Event};
    use room::tests::event_matching;
    let root = crate::storage::initialize()
        .unwrap()
        .settings
        .join("Diagnostics")
        .join(format!(
            "shared-pins-quic-{}",
            crate::identifiers::random_id()
        ));
    for name in ["host", "guest", "late"] {
        std::fs::create_dir_all(root.join(name)).unwrap();
    }
    let host = room::start(root.join("host"), "Host".into(), None, true);
    let (invite, _) = room::admission_tests::ready(&host);
    let guest = room::start(
        root.join("guest"),
        "Guest".into(),
        Some(invite.clone()),
        true,
    );
    let (_, guest_id) = room::admission_tests::ready(&guest);
    room::admission_tests::approve(&host, &guest_id);
    room::admission_tests::members(&host, 2);
    room::admission_tests::members(&guest, 2);
    guest
        .commands
        .blocking_send(Command::Text {
            id: crate::identifiers::random_id(),
            channel: crate::chat::channels::TextChannel::General,
            text: "Общее закрепление".into(),
            media: None,
            reply_to: None,
        })
        .unwrap();
    let Event::Message(message) = event_matching(
        &host,
        |event| matches!(event, Event::Message(message) if message.text == "Общее закрепление"),
    ) else {
        unreachable!()
    };
    let key = MessageKey::from(&message);
    host.commands
        .blocking_send(Command::SetSharedPin {
            key: key.clone(),
            pinned: true,
        })
        .unwrap();
    let pinned = |event: &Event| matches!(event, Event::SharedPins(pins) if pins.iter().any(|pin| pin.key == key && pin.pinned));
    event_matching(&host, pinned);
    event_matching(&guest, pinned);
    guest
        .commands
        .blocking_send(Command::SetSharedPin {
            key: key.clone(),
            pinned: false,
        })
        .unwrap();
    event_matching(&guest, |event| {
        matches!(
            event,
            Event::Status(Notice::Admission(AdmissionFailure::PinsCreatorOnly))
        )
    });
    assert!(
        SharedPins::load(&root.join("guest"), &invite)
            .unwrap()
            .all()[0]
            .pinned
    );
    // A late join must receive more than one bounded synchronization packet.
    for index in 1..70 {
        let target = serde_json::from_value(
            serde_json::json!({"author":guest_id,"id":format!("older-message-{index}")}),
        )
        .unwrap();
        host.commands
            .blocking_send(Command::SetSharedPin {
                key: target,
                pinned: true,
            })
            .unwrap();
    }
    let complete = |event: &Event| matches!(event, Event::SharedPins(pins) if pins.len() == 70);
    event_matching(&host, complete);
    event_matching(&guest, complete);
    let late = room::start(root.join("late"), "Late".into(), Some(invite.clone()), true);
    let (_, late_id) = room::admission_tests::ready(&late);
    room::admission_tests::approve(&host, &late_id);
    room::admission_tests::members(&host, 3);
    event_matching(&late, complete);
    room::admission_tests::members(&guest, 3);
    room::admission_tests::members(&late, 3);
    host.commands
        .blocking_send(Command::SetSharedPin {
            key: key.clone(),
            pinned: false,
        })
        .unwrap();
    let removed = |event: &Event| matches!(event, Event::SharedPins(pins) if pins.iter().any(|pin| pin.key == key && !pin.pinned));
    event_matching(&host, removed);
    event_matching(&guest, removed);
    event_matching(&late, removed);
    drop(host);
    room::admission_tests::members(&guest, 2);
    room::admission_tests::members(&late, 2);
    for name in ["guest", "late"] {
        let stored = SharedPins::load(&root.join(name), &invite).unwrap();
        assert_eq!(stored.all().len(), 70);
        assert!(
            !stored
                .all()
                .iter()
                .find(|pin| pin.key == key)
                .unwrap()
                .pinned
        );
    }
    drop((guest, late));
}

pub(crate) fn an_invalid_or_conflicting_batch_cannot_persist_its_valid_prefix() {
    let (directory, creator, invite, mut pins, key) = fixture();
    let first = pins.set(&creator, key.clone(), true).unwrap();
    let mut receiver = SharedPins::load(&directory.join("receiver"), &invite).unwrap();
    let mut invalid = first.clone();
    invalid.pinned = false;
    assert!(
        receiver
            .apply_many(vec![first.clone(), invalid.clone()])
            .is_err()
    );
    assert!(!receiver.path.exists());
    assert!(receiver.all().is_empty());
    invalid.signature = URL_SAFE_NO_PAD.encode(creator.sign(&invalid.signed_bytes()).to_bytes());
    assert!(receiver.apply_many(vec![first.clone(), invalid]).is_err());
    assert!(!receiver.path.exists());
    assert!(receiver.apply_many(vec![first.clone(); 65]).is_err());
    assert!(!receiver.path.exists());
    assert_eq!(
        receiver
            .apply_many(vec![first.clone(), first])
            .unwrap()
            .len(),
        1
    );
    assert_eq!(receiver.all().len(), 1);
    std::fs::remove_dir_all(directory).unwrap();
}

#[cfg(windows)]
pub(crate) fn shared_pin_commit_has_one_authoritative_file_and_failed_replacement_keeps_state() {
    use std::os::windows::fs::OpenOptionsExt;
    let (directory, creator, invite, mut pins, key) = fixture();
    std::fs::create_dir_all(pins.path.with_extension("backup.json")).unwrap();
    pins.set(&creator, key.clone(), true).unwrap();
    assert_eq!(
        pins.all(),
        SharedPins::load(&directory, &invite).unwrap().all()
    );
    let before = std::fs::read(&pins.path).unwrap();
    let lock = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&pins.path)
        .unwrap();
    assert!(pins.set(&creator, key, false).is_err());
    assert!(pins.all()[0].pinned);
    drop(lock);
    assert_eq!(std::fs::read(&pins.path).unwrap(), before);
    assert_eq!(
        pins.all(),
        SharedPins::load(&directory, &invite).unwrap().all()
    );
    std::fs::remove_dir_all(directory).unwrap();
}
