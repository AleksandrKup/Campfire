use super::*;
fn fixture() -> (PathBuf, SecretKey, Invite, Delegations, PublicKey) {
    let directory = crate::storage::initialize()
        .unwrap()
        .settings
        .join("Diagnostics")
        .join(format!("delegations-{}", super::super::random_id()));
    let creator = SecretKey::generate();
    let invite = Invite::create(creator.public().into(), "x".repeat(43), &creator).unwrap();
    let store = Delegations::load(&directory, &invite).unwrap();
    (
        directory,
        creator,
        invite,
        store,
        SecretKey::generate().public(),
    )
}
#[test]
fn admission_delegation_revocation_survives_restart_and_blocks_old_certificates() {
    let (directory, creator, invite, store, member) = fixture();
    assert!(!directory.exists());
    assert!(store.active(member).is_none());
    let granted = store.set(&creator, member, "Moderator", true).unwrap();
    store.ensure_current(&granted).unwrap();
    assert_eq!(
        granted.expires_at - granted.issued_at,
        MAX_DELEGATION_LIFETIME
    );
    assert!(granted.active_at(granted.expires_at - 1));
    assert!(!granted.active_at(granted.expires_at));
    let revoked = store.set(&creator, member, "Moderator", false).unwrap();
    assert_eq!(revoked.generation, 2);
    assert!(store.ensure_current(&granted).is_err());
    assert!(store.active(member).is_none());
    let reloaded = Delegations::load(&directory, &invite).unwrap();
    assert!(
        reloaded
            .apply_many(vec![granted.clone()])
            .unwrap()
            .is_empty()
    );
    assert_eq!(reloaded.decision(member), Some(revoked.clone()));
    assert_eq!(
        reloaded.set(&creator, member, "Moderator", false).unwrap(),
        revoked
    );
    let renewed = reloaded.set(&creator, member, "Moderator", true).unwrap();
    assert_eq!(renewed.generation, 3);
    assert!(reloaded.ensure_current(&granted).is_err());
    reloaded.ensure_current(&renewed).unwrap();
    std::fs::remove_dir_all(directory).unwrap();
}
#[test]
fn delegation_binds_every_permission_field_and_rejects_other_signers() {
    let (directory, creator, invite, store, member) = fixture();
    assert!(
        store
            .set(&SecretKey::generate(), member, "Moderator", true)
            .is_err()
    );
    assert!(
        store
            .set(&creator, creator.public(), "Creator", true)
            .is_err()
    );
    assert!(!directory.exists());
    let granted = store.set(&creator, member, "Moderator", true).unwrap();
    for field in [
        "version",
        "room",
        "authority",
        "member",
        "generation",
        "permission_epoch",
        "may_admit",
        "issued_at",
        "expires_at",
        "name",
    ] {
        let mut changed = serde_json::to_value(&granted).unwrap();
        match field {
            "version" => changed[field] = 2.into(),
            "room" => changed[field] = "0".repeat(64).into(),
            "authority" | "member" => {
                changed[field] = serde_json::to_value(SecretKey::generate().public()).unwrap()
            }
            "generation" | "permission_epoch" => changed[field] = 99.into(),
            "may_admit" => changed[field] = false.into(),
            "issued_at" => changed[field] = (granted.issued_at - 1).into(),
            "expires_at" => changed[field] = (granted.expires_at - 1).into(),
            "name" => changed[field] = "Other moderator".into(),
            _ => unreachable!(),
        }
        assert!(
            serde_json::from_value::<AdmissionDelegation>(changed)
                .unwrap()
                .verify(invite.host.id, &invite.room_id())
                .is_err(),
            "{field}"
        );
    }
    std::fs::remove_dir_all(directory).unwrap();
}
#[test]
fn delegation_batches_are_atomic_and_expired_certificates_never_grant_admission() {
    let (directory, creator, invite, store, member) = fixture();
    let granted = store.set(&creator, member, "Moderator", true).unwrap();
    let receiver = Delegations::load(&directory.join("receiver"), &invite).unwrap();
    let mut conflict = granted.clone();
    conflict.may_admit = false;
    assert!(
        receiver
            .apply_many(vec![granted.clone(), conflict.clone()])
            .is_err()
    );
    assert!(!receiver.path.exists());
    conflict.signature = URL_SAFE_NO_PAD.encode(creator.sign(&conflict.signed_bytes()).to_bytes());
    assert!(
        receiver
            .apply_many(vec![granted.clone(), conflict])
            .is_err()
    );
    assert!(!receiver.path.exists());
    assert!(receiver.apply_many(vec![granted.clone(); 65]).is_err());
    assert!(!receiver.path.exists());
    let mut expired = granted;
    expired.generation = 5;
    expired.issued_at = timestamp() - MAX_DELEGATION_LIFETIME - 5;
    expired.expires_at = expired.issued_at + MAX_DELEGATION_LIFETIME;
    expired.signature = URL_SAFE_NO_PAD.encode(creator.sign(&expired.signed_bytes()).to_bytes());
    receiver.apply_many(vec![expired.clone()]).unwrap();
    assert!(receiver.active(member).is_none());
    assert!(receiver.ensure_current(&expired).is_err());
    receiver.ensure_not_revoked(&expired).unwrap();
    assert_eq!(
        Delegations::load(&directory.join("receiver"), &invite)
            .unwrap()
            .decision(member),
        Some(expired)
    );
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn renewing_admission_permissions_keeps_existing_permits_but_revocation_does_not() {
    let (directory, creator, _, store, member) = fixture();
    let original = store.set(&creator, member, "Moderator", true).unwrap();
    let renewed = store.set(&creator, member, "Moderator", true).unwrap();
    assert_eq!(renewed.generation, original.generation + 1);
    assert_eq!(renewed.permission_epoch, original.permission_epoch);
    store.ensure_current(&original).unwrap();
    store.set(&creator, member, "Moderator", false).unwrap();
    assert!(store.ensure_current(&original).is_err());
    let restored = store.set(&creator, member, "Moderator", true).unwrap();
    assert!(restored.permission_epoch > renewed.permission_epoch);
    assert!(store.ensure_current(&original).is_err());
    assert!(store.ensure_current(&renewed).is_err());
    store.ensure_current(&restored).unwrap();
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
#[cfg(windows)]
fn permission_commit_cannot_diverge_on_backup_or_authoritative_file_write_errors() {
    use std::os::windows::fs::OpenOptionsExt;
    let (directory, creator, invite, store, member) = fixture();
    std::fs::create_dir_all(store.path.with_extension("backup.json")).unwrap();
    store.set(&creator, member, "Moderator", true).unwrap();
    assert_eq!(
        store.all(),
        Delegations::load(&directory, &invite).unwrap().all()
    );
    let before = std::fs::read(&store.path).unwrap();
    let lock = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&store.path)
        .unwrap();
    assert!(store.set(&creator, member, "Moderator", false).is_err());
    assert!(store.active(member).is_some());
    drop(lock);
    assert_eq!(std::fs::read(&store.path).unwrap(), before);
    assert_eq!(
        store.all(),
        Delegations::load(&directory, &invite).unwrap().all()
    );
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn real_quic_organizer_admits_a_new_key_after_creator_stops_and_preserves_chat_and_voice() {
    use crate::networking::room::{self, Command, Event};
    use room::tests::event_matching;
    let root = crate::storage::initialize()
        .unwrap()
        .settings
        .join("Diagnostics")
        .join(format!(
            "organizer-offline-{}",
            crate::identifiers::random_id()
        ));
    for name in ["creator", "organizer", "neighbor", "new"] {
        std::fs::create_dir_all(root.join(name)).unwrap();
    }
    // Force the admission organizer to differ from the discovery coordinator.
    let mut identities = [SecretKey::generate(), SecretKey::generate()];
    identities.sort_by_key(|identity| identity.public().to_string());
    std::fs::write(root.join("neighbor/identity.key"), identities[0].to_bytes()).unwrap();
    std::fs::write(
        root.join("organizer/identity.key"),
        identities[1].to_bytes(),
    )
    .unwrap();
    let creator = room::start(root.join("creator"), "Creator".into(), None, true);
    let (invite, _) = room::admission_tests::ready(&creator);
    let organizer = room::start(
        root.join("organizer"),
        "Organizer".into(),
        Some(invite.clone()),
        true,
    );
    let (_, organizer_id) = room::admission_tests::ready(&organizer);
    room::admission_tests::approve(&creator, &organizer_id);
    room::admission_tests::members(&creator, 2);
    room::admission_tests::members(&organizer, 2);
    let neighbor = room::start(
        root.join("neighbor"),
        "Neighbor".into(),
        Some(invite.clone()),
        true,
    );
    let (_, neighbor_id) = room::admission_tests::ready(&neighbor);
    room::admission_tests::approve(&creator, &neighbor_id);
    room::admission_tests::members(&creator, 3);
    room::admission_tests::members(&organizer, 3);
    room::admission_tests::members(&neighbor, 3);
    let organizer_key = organizer_id.parse().unwrap();
    creator
        .commands
        .blocking_send(Command::SetAdmissionDelegation {
            member: organizer_key,
            may_admit: true,
        })
        .unwrap();
    let granted = |event: &Event| matches!(event, Event::AdmissionDelegations(decisions) if decisions.iter().any(|decision| decision.member == organizer_key && decision.may_admit));
    event_matching(&creator, granted);
    event_matching(&organizer, granted);
    event_matching(&neighbor, granted);
    organizer
        .commands
        .blocking_send(Command::PrepareOrganizerInvitation)
        .unwrap();
    let Event::InvitationUpdated(link) = event_matching(
        &organizer,
        |event| matches!(event, Event::InvitationUpdated(invite) if invite.admission_seed.is_some()),
    ) else {
        unreachable!()
    };
    link.validate().unwrap();
    assert_eq!(link.room_id(), invite.room_id());
    assert_eq!(link.admission_seed.as_ref().unwrap().id, organizer_key);
    creator.stop_and_wait().unwrap();
    drop(creator);
    room::admission_tests::members(&organizer, 2);
    room::admission_tests::members(&neighbor, 2);
    let guest = room::start(root.join("new"), "New participant".into(), Some(link), true);
    let (_, guest_id) = room::admission_tests::ready(&guest);
    room::admission_tests::approve(&organizer, &guest_id);
    expect_members(&organizer, "organizer after admitting new key", 3);
    expect_members(&guest, "new guest after admission", 3);
    expect_members(&neighbor, "neighbor after delegated admission", 3);
    guest
        .commands
        .blocking_send(Command::Text {
            channel: crate::chat::channels::TextChannel::General,
            text: "Admitted without creator".into(),
            media: None,
            reply_to: None,
        })
        .unwrap();
    for receiver in [&organizer, &neighbor] {
        event_matching(
            receiver,
            |event| matches!(event, Event::Message(message) if message.author == guest_id && message.text == "Admitted without creator"),
        );
    }
    room::tests::join_fixture_voice(&[&organizer, &neighbor, &guest]);
    let packet = crate::media::voice_codec::VoiceEncoder::new()
        .unwrap()
        .encode(
            crate::media::voice_codec::VoiceHeader {
                session: 903,
                sequence: 0,
            },
            &[0; crate::media::voice_codec::FRAME_SAMPLES],
        )
        .unwrap();
    guest.audio.blocking_send(packet.clone()).unwrap();
    for receiver in [&organizer, &neighbor] {
        assert_eq!(
            receiver
                .audio_events
                .recv_timeout(std::time::Duration::from_secs(3))
                .unwrap()
                .1,
            packet
        );
    }
    let reply = crate::media::voice_codec::VoiceEncoder::new()
        .unwrap()
        .encode(
            crate::media::voice_codec::VoiceHeader {
                session: 904,
                sequence: 0,
            },
            &[0; crate::media::voice_codec::FRAME_SAMPLES],
        )
        .unwrap();
    neighbor.audio.blocking_send(reply.clone()).unwrap();
    for receiver in [&organizer, &guest] {
        assert_eq!(
            receiver
                .audio_events
                .recv_timeout(std::time::Duration::from_secs(3))
                .unwrap()
                .1,
            reply
        );
    }
    organizer
        .commands
        .blocking_send(Command::Text {
            channel: crate::chat::channels::TextChannel::General,
            text: "Organizer response".into(),
            media: None,
            reply_to: None,
        })
        .unwrap();
    for receiver in [&guest, &neighbor] {
        event_matching(
            receiver,
            |event| matches!(event, Event::Message(message) if message.author == organizer_id && message.text == "Organizer response"),
        );
    }
    let stored: super::super::admission::Permit = serde_json::from_slice(
        &std::fs::read(
            root.join("new/RoomAdmission")
                .join(format!("{}.permit.json", invite.room_id())),
        )
        .unwrap(),
    )
    .unwrap();
    assert_eq!(stored.delegated_by(), Some(organizer_key));
    for handle in [&organizer, &neighbor, &guest] {
        handle.stop_and_wait().unwrap();
    }
    drop((organizer, neighbor, guest));
    std::fs::remove_dir_all(root).unwrap();
}

fn expect_members(handle: &super::super::RoomHandle, label: &str, expected: usize) {
    use super::super::Event;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
    let mut last_members = Vec::new();
    let mut statuses = Vec::new();
    while std::time::Instant::now() < deadline {
        match handle
            .events
            .recv_timeout(std::time::Duration::from_millis(100))
        {
            Ok(Event::Members(members)) => {
                last_members = members.iter().map(|member| member.name.clone()).collect();
                if members.len() == expected {
                    return;
                }
            }
            Ok(Event::Status(status)) => {
                statuses.push(status);
            }
            Ok(Event::AdmissionRequested { member, .. }) => {
                panic!("Unexpected approval on {label}: {}", member.name);
            }
            _ => {}
        }
    }
    panic!("{label}: expected {expected}, members={last_members:?}, statuses={statuses:?}");
}

#[test]
fn real_quic_revoking_admission_power_invalidates_guest_permit_and_creator_can_reconfirm_it() {
    use crate::networking::room::{self, Command, Event};
    use room::tests::event_matching;
    let root = crate::storage::initialize()
        .unwrap()
        .settings
        .join("Diagnostics")
        .join(format!(
            "organizer-revoke-{}",
            crate::identifiers::random_id()
        ));
    for name in ["creator", "organizer", "guest"] {
        std::fs::create_dir_all(root.join(name)).unwrap();
    }
    let creator = room::start(root.join("creator"), "Creator".into(), None, true);
    let (invite, _) = room::admission_tests::ready(&creator);
    let organizer = room::start(
        root.join("organizer"),
        "Organizer".into(),
        Some(invite.clone()),
        true,
    );
    let (_, organizer_id) = room::admission_tests::ready(&organizer);
    room::admission_tests::approve(&creator, &organizer_id);
    room::admission_tests::members(&creator, 2);
    room::admission_tests::members(&organizer, 2);
    let organizer_key = organizer_id.parse().unwrap();
    creator
        .commands
        .blocking_send(Command::SetAdmissionDelegation {
            member: organizer_key,
            may_admit: true,
        })
        .unwrap();
    let granted = |event: &Event| matches!(event, Event::AdmissionDelegations(decisions) if decisions.iter().any(|decision| decision.member == organizer_key && decision.may_admit));
    event_matching(&creator, granted);
    event_matching(&organizer, granted);
    organizer
        .commands
        .blocking_send(Command::PrepareOrganizerInvitation)
        .unwrap();
    let Event::InvitationUpdated(link) = event_matching(
        &organizer,
        |event| matches!(event, Event::InvitationUpdated(invite) if invite.admission_seed.is_some()),
    ) else {
        unreachable!()
    };
    let guest = room::start(root.join("guest"), "Guest".into(), Some(link), true);
    let (_, guest_id) = room::admission_tests::ready(&guest);
    // Keep the creator's independent request pending; the first permit must come from the organizer.
    let Event::AdmissionRequested {
        id: creator_request,
        member,
    } = event_matching(
        &creator,
        |event| matches!(event, Event::AdmissionRequested {member, ..} if member.address.id.to_string() == guest_id),
    )
    else {
        unreachable!()
    };
    assert_eq!(member.address.id.to_string(), guest_id);
    room::admission_tests::approve(&organizer, &guest_id);
    expect_members(&organizer, "organizer with delegated guest", 3);
    expect_members(&guest, "guest before creator approval", 2);
    let permit_path = root
        .join("guest/RoomAdmission")
        .join(format!("{}.permit.json", invite.room_id()));
    let original: super::super::admission::Permit =
        serde_json::from_slice(&std::fs::read(&permit_path).unwrap()).unwrap();
    assert_eq!(original.delegated_by(), Some(organizer_key));
    creator
        .commands
        .blocking_send(Command::SetAdmissionDelegation {
            member: organizer_key,
            may_admit: false,
        })
        .unwrap();
    let revoked = |event: &Event| matches!(event, Event::AdmissionDelegations(decisions) if decisions.iter().any(|decision| decision.member == organizer_key && !decision.may_admit));
    event_matching(&creator, revoked);
    event_matching(&organizer, revoked);
    event_matching(&guest, revoked);
    expect_members(&organizer, "organizer after power revocation", 2);
    expect_members(&guest, "guest whose delegated permit was revoked", 1);
    assert!(
        !Delegations::load(&root.join("guest"), &invite)
            .unwrap()
            .decision(organizer_key)
            .unwrap()
            .may_admit
    );
    creator
        .commands
        .blocking_send(Command::AdmissionDecision {
            id: creator_request,
            allow: true,
        })
        .unwrap();
    expect_members(&creator, "creator after reconfirmation", 3);
    expect_members(&guest, "guest after creator reconfirmation", 3);
    expect_members(&organizer, "ordinary member after reconfirmation", 3);
    let confirmed: super::super::admission::Permit =
        serde_json::from_slice(&std::fs::read(&permit_path).unwrap()).unwrap();
    assert!(confirmed.delegated_by().is_none());
    guest
        .commands
        .blocking_send(Command::Text {
            channel: crate::chat::channels::TextChannel::General,
            text: "Creator reconfirmed".into(),
            media: None,
            reply_to: None,
        })
        .unwrap();
    for receiver in [&creator, &organizer] {
        event_matching(
            receiver,
            |event| matches!(event, Event::Message(message) if message.author == guest_id && message.text == "Creator reconfirmed"),
        );
    }
    for handle in [&creator, &organizer, &guest] {
        handle.stop_and_wait().unwrap();
    }
    drop((creator, organizer, guest));
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn restoring_older_delegations_cannot_restore_revoked_power_and_tampering_is_atomic() {
    let (directory, creator, invite, store, member) = fixture();
    let granted = store.set(&creator, member, "Organizer", true).unwrap();
    let backup = export_profile_delegations(&directory).unwrap();
    let revoked = store.set(&creator, member, "Organizer", false).unwrap();
    crate::networking::room::ProfilePolicies::prepare(&directory, &[], &backup)
        .and_then(|policies| policies.write())
        .unwrap();
    assert_eq!(
        Delegations::load(&directory, &invite)
            .unwrap()
            .decision(member),
        Some(revoked)
    );
    let before = std::fs::read(&store.path).unwrap();
    let mut altered = granted;
    altered.may_admit = false;
    assert!(
        crate::networking::room::ProfilePolicies::prepare(&directory, &[], &[altered]).is_err()
    );
    assert_eq!(std::fs::read(&store.path).unwrap(), before);
    std::fs::remove_dir_all(directory).unwrap();
}
#[test]
#[cfg(windows)]
fn encrypted_profile_restore_preserves_delegations_access_policy_and_windows_key_protection() {
    use crate::profile_keys::{self, Identity};
    let (directory, creator, invite, store, organizer) = fixture();
    let granted = store.set(&creator, organizer, "Organizer", true).unwrap();
    let access = super::super::access::AccessStore::load(&directory, &invite).unwrap();
    let denied_member = SecretKey::generate().public();
    access.set(&creator, denied_member, "Denied", true).unwrap();
    std::fs::write(directory.join("identity.key"), creator.to_bytes()).unwrap();
    std::fs::write(directory.join("contacts.key"), [7; 32]).unwrap();
    profile_keys::set_enabled(&directory, true).unwrap();
    let paths = crate::storage::DataPaths {
        root: directory.clone(),
        settings: directory.clone(),
        chats: directory.join("Chats"),
        files: directory.join("Files"),
    };
    let password =
        || age::secrecy::SecretString::from("synthetic-delegation-backup-passphrase".to_owned());
    let backup = crate::profile_backup::export(
        &paths,
        r#"{"schema_version":1,"name":"Organizer backup"}"#,
        password(),
    )
    .unwrap();
    let prepared = crate::profile_import::inspect(&backup, password()).unwrap();
    let conflict_target = directory.join("diverged-profile");
    let local = Delegations::load(&conflict_target, &invite).unwrap();
    let local_decision = local
        .set(&creator, organizer, "Local organizer", false)
        .unwrap();
    let conflict = crate::profile_import::schedule(&conflict_target, &prepared).unwrap_err();
    assert!(
        conflict
            .to_string()
            .contains("Конфликт поколений полномочий")
    );
    assert!(
        !conflict_target
            .join(crate::profile_import::PENDING_PROFILE)
            .exists()
    );
    assert!(!conflict_target.join("Recovery").exists());
    assert_eq!(
        crate::profile_import::apply_pending(&conflict_target).unwrap(),
        crate::profile_import::ImportOutcome::Idle
    );
    assert_eq!(local.decision(organizer), Some(local_decision));

    // A local decision can also arrive between scheduling and the next launch.
    let late_target = directory.join("diverged-after-scheduling");
    crate::profile_import::schedule(&late_target, &prepared).unwrap();
    let late = Delegations::load(&late_target, &invite).unwrap();
    late.set(&creator, organizer, "Local organizer", false)
        .unwrap();
    assert!(matches!(
        crate::profile_import::apply_pending(&late_target).unwrap(),
        crate::profile_import::ImportOutcome::KeptCurrent(_)
    ));
    assert!(
        !late_target
            .join(crate::profile_import::SCHEDULED_PROFILE)
            .is_file()
    );
    assert!(!late_target.join("identity.key").exists());
    assert!(
        super::super::export_profile_access(&late_target)
            .unwrap()
            .is_empty()
    );

    let target = directory.join("protected-restored");
    std::fs::create_dir_all(&target).unwrap();
    std::fs::write(target.join("identity.key"), [23; 32]).unwrap();
    std::fs::write(target.join("contacts.key"), [29; 32]).unwrap();
    profile_keys::set_enabled(&target, true).unwrap();
    let recovery = crate::profile_import::schedule(&target, &prepared).unwrap();
    assert!(
        std::fs::read(target.join(crate::profile_import::SCHEDULED_PROFILE))
            .unwrap()
            .starts_with(b"CampfireDPAPI\0")
    );
    assert_eq!(
        *profile_keys::read_key(&recovery, Identity::Room)
            .unwrap()
            .unwrap(),
        [23; 32]
    );
    assert_eq!(
        crate::profile_import::apply_pending(&target).unwrap(),
        crate::profile_import::ImportOutcome::Restored
    );
    assert!(profile_keys::enabled(&target).unwrap());
    assert_eq!(
        *profile_keys::read_key(&target, Identity::Room)
            .unwrap()
            .unwrap(),
        creator.to_bytes()
    );
    assert_ne!(
        std::fs::read(target.join("identity.key")).unwrap(),
        creator.to_bytes()
    );
    assert_eq!(
        Delegations::load(&target, &invite)
            .unwrap()
            .decision(organizer),
        Some(granted)
    );
    assert!(
        super::super::access::AccessStore::load(&target, &invite)
            .unwrap()
            .is_revoked(denied_member)
    );
    for filename in ["settings.json", "settings.backup.json"] {
        let settings: serde_json::Value =
            serde_json::from_slice(&std::fs::read(target.join(filename)).unwrap()).unwrap();
        assert_eq!(
            settings["schema_version"],
            crate::profile_settings::SETTINGS_SCHEMA_VERSION
        );
    }
    let restored = Delegations::load(&target, &invite).unwrap();
    let revoked = restored
        .set(&creator, organizer, "Organizer", false)
        .unwrap();
    crate::profile_import::schedule(&target, &prepared).unwrap();
    crate::profile_import::apply_pending(&target).unwrap();
    assert_eq!(
        Delegations::load(&target, &invite)
            .unwrap()
            .decision(organizer),
        Some(revoked.clone())
    );
    for version in [1, 2] {
        let legacy = serde_json::json!({"format":"campfire-profile","version":version,
            "settings":{"schema_version":1}, "room_key":creator.to_bytes().to_vec(), "contacts_key":vec![7;32]});
        profile_keys::write_secret_file(
            &target,
            &target.join(crate::profile_import::PENDING_PROFILE),
            legacy.to_string().as_bytes(),
        )
        .unwrap();
        assert_eq!(
            crate::profile_import::apply_pending(&target).unwrap(),
            crate::profile_import::ImportOutcome::Restored
        );
        assert_eq!(
            Delegations::load(&target, &invite)
                .unwrap()
                .decision(organizer),
            Some(revoked.clone())
        );
        assert!(profile_keys::enabled(&target).unwrap());
        let settings: serde_json::Value =
            serde_json::from_slice(&std::fs::read(target.join("settings.json")).unwrap()).unwrap();
        assert_eq!(
            settings["schema_version"],
            crate::profile_settings::SETTINGS_SCHEMA_VERSION
        );
    }
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn real_quic_pending_request_closes_when_the_organizer_loses_admission_power() {
    use crate::networking::room::{self, Command, Event};
    use room::tests::event_matching;
    let root = crate::storage::initialize()
        .unwrap()
        .settings
        .join("Diagnostics")
        .join(format!(
            "organizer-pending-{}",
            crate::identifiers::random_id()
        ));
    for name in ["creator", "organizer", "guest"] {
        std::fs::create_dir_all(root.join(name)).unwrap();
    }
    let creator = room::start(root.join("creator"), "Creator".into(), None, true);
    let (invite, _) = room::admission_tests::ready(&creator);
    let organizer = room::start(
        root.join("organizer"),
        "Organizer".into(),
        Some(invite.clone()),
        true,
    );
    let (_, organizer_id) = room::admission_tests::ready(&organizer);
    room::admission_tests::approve(&creator, &organizer_id);
    room::admission_tests::members(&creator, 2);
    room::admission_tests::members(&organizer, 2);
    let organizer_key = organizer_id.parse().unwrap();
    creator
        .commands
        .blocking_send(Command::SetAdmissionDelegation {
            member: organizer_key,
            may_admit: true,
        })
        .unwrap();
    event_matching(
        &organizer,
        |event| matches!(event, Event::AdmissionDelegations(decisions) if decisions.iter().any(|decision| decision.member == organizer_key && decision.may_admit)),
    );
    organizer
        .commands
        .blocking_send(Command::PrepareOrganizerInvitation)
        .unwrap();
    let Event::InvitationUpdated(link) = event_matching(
        &organizer,
        |event| matches!(event, Event::InvitationUpdated(invite) if invite.admission_seed.is_some()),
    ) else {
        unreachable!()
    };
    let guest = room::start(root.join("guest"), "Unapproved".into(), Some(link), true);
    let (_, guest_id) = room::admission_tests::ready(&guest);
    let Event::AdmissionRequested {
        id: request,
        member,
    } = event_matching(
        &organizer,
        |event| matches!(event, Event::AdmissionRequested {member, ..} if member.address.id.to_string() == guest_id),
    )
    else {
        unreachable!()
    };
    assert_eq!(member.address.id.to_string(), guest_id);
    creator
        .commands
        .blocking_send(Command::SetAdmissionDelegation {
            member: organizer_key,
            may_admit: false,
        })
        .unwrap();
    event_matching(
        &organizer,
        |event| matches!(event, Event::AdmissionFinished(id) if id == &request),
    );
    assert!(
        !root
            .join("guest/RoomAdmission")
            .join(format!("{}.permit.json", invite.room_id()))
            .exists()
    );
    assert!(
        !root
            .join("organizer/RoomAdmission")
            .join(format!("{}.approved.json", invite.room_id()))
            .exists()
    );
    for handle in [&creator, &organizer, &guest] {
        handle.stop_and_wait().unwrap();
    }
    drop((creator, organizer, guest));
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn real_quic_an_offline_assigned_organizer_learns_its_certificate_without_creator_or_old_permit() {
    use crate::networking::room::{self, Command, Event};
    use room::tests::event_matching;
    let root = crate::storage::initialize()
        .unwrap()
        .settings
        .join("Diagnostics")
        .join(format!(
            "organizer-bootstrap-{}",
            crate::identifiers::random_id()
        ));
    for name in ["creator", "neighbor", "organizer"] {
        std::fs::create_dir_all(root.join(name)).unwrap();
    }
    let organizer_key = SecretKey::generate();
    std::fs::write(
        root.join("organizer/identity.key"),
        organizer_key.to_bytes(),
    )
    .unwrap();
    let creator = room::start(root.join("creator"), "Creator".into(), None, true);
    let (invite, _) = room::admission_tests::ready(&creator);
    let neighbor = room::start(
        root.join("neighbor"),
        "Neighbor".into(),
        Some(invite.clone()),
        true,
    );
    let (_, neighbor_id) = room::admission_tests::ready(&neighbor);
    room::admission_tests::approve(&creator, &neighbor_id);
    room::admission_tests::members(&creator, 2);
    let Event::Members(members) = event_matching(
        &neighbor,
        |event| matches!(event, Event::Members(members) if members.len() == 2),
    ) else {
        unreachable!()
    };
    let address = members
        .iter()
        .find(|member| member.address.id.to_string() == neighbor_id)
        .unwrap()
        .address
        .clone();
    creator
        .commands
        .blocking_send(Command::SetAdmissionDelegation {
            member: organizer_key.public(),
            may_admit: true,
        })
        .unwrap();
    event_matching(
        &neighbor,
        |event| matches!(event, Event::AdmissionDelegations(decisions) if decisions.iter().any(|decision| decision.member == organizer_key.public() && decision.may_admit)),
    );
    creator.stop_and_wait().unwrap();
    drop(creator);
    room::admission_tests::members(&neighbor, 1);
    let mut link = invite.clone();
    link.admission_seed = Some(address);
    let organizer = room::start(
        root.join("organizer"),
        "New organizer".into(),
        Some(link),
        true,
    );
    room::admission_tests::ready(&organizer);
    event_matching(
        &organizer,
        |event| matches!(event, Event::AdmissionDelegations(decisions) if decisions.iter().any(|decision| decision.member == organizer_key.public() && decision.may_admit)),
    );
    expect_members(&organizer, "offline-assigned organizer", 2);
    expect_members(&neighbor, "peer trusting creator certificate", 2);
    let saved = Delegations::load(&root.join("organizer"), &invite).unwrap();
    assert!(saved.active(organizer_key.public()).is_some());
    assert!(
        root.join("organizer/RoomAdmission")
            .join(format!("{}.permit.json", invite.room_id()))
            .exists()
    );
    for handle in [&organizer, &neighbor] {
        handle.stop_and_wait().unwrap();
    }
    drop((organizer, neighbor));
    std::fs::remove_dir_all(root).unwrap();
}
