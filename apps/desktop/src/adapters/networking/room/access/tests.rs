use super::*;
fn fixture() -> (PathBuf, SecretKey, Invite, AccessStore) {
    let directory = crate::storage::initialize()
        .unwrap()
        .settings
        .join("Diagnostics")
        .join(format!("access-{}", super::super::random_id()));
    let authority = SecretKey::generate();
    let invitation = Invite::create(authority.public().into(), "x".repeat(43), &authority).unwrap();
    let store = AccessStore::load(&directory, &invitation).unwrap();
    (directory, authority, invitation, store)
}
#[test]
fn revocation_restore_and_generations_survive_reload_and_reject_older_decisions() {
    let (directory, authority, invitation, store) = fixture();
    let member = SecretKey::generate().public();
    assert!(!store.is_revoked(member));
    assert!(store.all().is_empty());
    assert!(!directory.exists());
    let denied = store.set(&authority, member, "Friend", true).unwrap();
    assert!(store.is_revoked(member));
    assert_eq!(denied.generation, 1);
    assert_eq!(
        store.set(&authority, member, "Another name", true).unwrap(),
        denied
    );
    let restored = store.set(&authority, member, "Friend", false).unwrap();
    assert_eq!(restored.generation, 2);
    assert!(!store.is_revoked(member));
    let reopened = AccessStore::load(&directory, &invitation).unwrap();
    assert!(!reopened.apply(denied).unwrap());
    assert!(!reopened.is_revoked(member));
    assert_eq!(reopened.decision(member), Some(restored.clone()));
    assert!(!reopened.apply(restored).unwrap());
    let denied_again = reopened.set(&authority, member, "Friend", true).unwrap();
    assert_eq!(denied_again.generation, 3);
    assert!(reopened.is_revoked(member));
    assert_eq!(
        AccessStore::load(&directory, &invitation).unwrap().all(),
        vec![denied_again]
    );
}
#[test]
fn access_decisions_bind_authority_room_member_state_generation_and_name() {
    let (_directory, authority, invitation, store) = fixture();
    let member = SecretKey::generate().public();
    assert!(
        store
            .set(&SecretKey::generate(), member, "Friend", true)
            .is_err()
    );
    assert!(
        store
            .set(&authority, authority.public(), "Creator", true)
            .is_err()
    );
    let decision = store.set(&authority, member, "Friend", true).unwrap();
    let mut mutations = Vec::new();
    let mut changed = decision.clone();
    changed.name = "Other".into();
    mutations.push(changed);
    let mut changed = decision.clone();
    changed.revoked = false;
    mutations.push(changed);
    let mut changed = decision.clone();
    changed.generation += 1;
    mutations.push(changed);
    let mut changed = decision.clone();
    changed.member = SecretKey::generate().public();
    mutations.push(changed);
    let mut changed = decision.clone();
    changed.room = "0".repeat(64);
    mutations.push(changed);
    let mut changed = decision.clone();
    changed.version = 2;
    mutations.push(changed);
    let mut changed = decision.clone();
    changed.issued_at = timestamp() + 301;
    mutations.push(changed);
    for changed in mutations {
        assert!(store.apply(changed).is_err());
    }
    let other = Invite::create(authority.public().into(), "y".repeat(43), &authority).unwrap();
    assert!(
        decision
            .verify(authority.public(), &other.room_id())
            .is_err()
    );
    assert!(
        decision
            .verify(SecretKey::generate().public(), &invitation.room_id())
            .is_err()
    );
    let mut conflicting = decision.clone();
    conflicting.name = "Renamed".into();
    conflicting.signature =
        URL_SAFE_NO_PAD.encode(authority.sign(&conflicting.signed_bytes()).to_bytes());
    assert!(store.apply(conflicting).is_err());
    assert_eq!(store.decision(member), Some(decision));
}
#[test]
fn corrupted_or_future_access_files_are_never_replaced_and_close_proofs_are_small() {
    let (directory, authority, invitation, store) = fixture();
    let decision = store
        .set(
            &authority,
            SecretKey::generate().public(),
            &"😀".repeat(40),
            true,
        )
        .unwrap();
    let reason = close_reason_bytes(&decision).unwrap();
    assert!(reason.len() <= MAX_CLOSE_BYTES);
    let restored: AccessDecision =
        serde_json::from_slice(reason.strip_prefix(CLOSE_PREFIX).unwrap()).unwrap();
    restored
        .verify(authority.public(), &invitation.room_id())
        .unwrap();
    for bytes in [
        b"not json".to_vec(),
        br#"{"version":2,"decisions":[]}"#.to_vec(),
    ] {
        std::fs::write(&store.path, &bytes).unwrap();
        assert!(AccessStore::load(&directory, &invitation).is_err());
        assert_eq!(std::fs::read(&store.path).unwrap(), bytes);
    }
}

#[test]
fn real_quic_revocation_disconnects_the_key_rejects_its_old_permit_and_allows_a_newer_restoration()
{
    use crate::networking::room::{self, Command, Event, Member, Presence, RoomMessage};
    use room::tests::event_matching;
    use std::time::Duration;
    let root = crate::storage::initialize()
        .unwrap()
        .settings
        .join("Diagnostics")
        .join(format!("access-quic-{}", crate::identifiers::random_id()));
    for name in ["host", "guest", "neighbor"] {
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
    let neighbor = room::start(
        root.join("neighbor"),
        "Neighbor".into(),
        Some(invite.clone()),
        true,
    );
    let (_, neighbor_id) = room::admission_tests::ready(&neighbor);
    room::admission_tests::approve(&host, &neighbor_id);
    let Event::Members(members) = event_matching(
        &host,
        |event| matches!(event, Event::Members(members) if members.len() == 3),
    ) else {
        unreachable!()
    };
    let neighbor_address = members
        .iter()
        .find(|member| member.address.id.to_string() == neighbor_id)
        .unwrap()
        .address
        .clone();
    room::admission_tests::members(&guest, 3);
    room::admission_tests::members(&neighbor, 3);
    room::tests::join_fixture_voice(&[&host, &guest, &neighbor]);
    let packet = crate::media::voice_codec::VoiceEncoder::new()
        .unwrap()
        .encode(
            crate::media::voice_codec::VoiceHeader {
                session: 901,
                sequence: 0,
            },
            &[0; crate::media::voice_codec::FRAME_SAMPLES],
        )
        .unwrap();
    guest.audio.blocking_send(packet.clone()).unwrap();
    assert_eq!(
        neighbor
            .audio_events
            .recv_timeout(Duration::from_secs(3))
            .unwrap()
            .1,
        packet
    );
    let guest_key: PublicKey = guest_id.parse().unwrap();
    let old_permit: room::admission::Permit = serde_json::from_slice(
        &std::fs::read(
            root.join("guest/RoomAdmission")
                .join(format!("{}.permit.json", invite.room_id())),
        )
        .unwrap(),
    )
    .unwrap();
    let identity = SecretKey::from_bytes(
        &std::fs::read(root.join("guest/identity.key"))
            .unwrap()
            .try_into()
            .unwrap(),
    );
    host.commands
        .blocking_send(Command::SetMemberAccess {
            member: guest_key,
            revoked: true,
        })
        .unwrap();
    for handle in [&host, &neighbor] {
        event_matching(
            handle,
            |event| matches!(event, Event::MemberAccess(decisions) if decisions.iter().any(|decision| decision.member == guest_key && decision.revoked)),
        );
    }
    event_matching(&guest, |event| matches!(event, Event::AccessRevoked));
    guest.stop_and_wait().unwrap();
    room::admission_tests::members(&host, 2);
    room::admission_tests::members(&neighbor, 2);
    while let Ok((peer, _)) = host.audio_events.try_recv() {
        assert_ne!(peer, guest_id);
    }
    assert!(
        AccessStore::load(&root.join("guest"), &invite)
            .unwrap()
            .is_revoked(guest_key)
    );
    tokio::runtime::Runtime::new().unwrap().block_on(async {
        let attacker = room::loopback_endpoint_builder()
            .unwrap()
            .secret_key(identity)
            .bind()
            .await
            .unwrap();
        for address in [invite.host.clone(), neighbor_address.clone()] {
            let connection = attacker.connect(address, room::ALPN).await.unwrap();
            let (mut sender, mut receiver) = connection.open_bi().await.unwrap();
            room::protocol::write_wire(
                &mut sender,
                &RoomMessage::SecureHello {
                    admission_delegations: Vec::new(),
                    access_decisions: Vec::new(),
                    invitation: Box::new(invite.clone()),
                    member: Box::new(Member {
                        structured_calls: true,
                        name: "Guest".into(),
                        address: attacker.addr(),
                        presence: Presence::default(),
                        contact: None,
                    }),
                    permit: Some(old_permit.clone()),
                    grant: None,
                },
            )
            .await
            .unwrap();
            let RoomMessage::AccessRevoked(decision) = tokio::time::timeout(
                Duration::from_secs(4),
                room::protocol::read_wire(&mut receiver),
            )
            .await
            .unwrap()
            .unwrap() else {
                panic!("Old permit bypassed revocation");
            };
            decision.verify(invite.host.id, &invite.room_id()).unwrap();
            assert!(decision.revoked);
            assert_eq!(decision.member, guest_key);
            connection.close(0u32.into(), b"done");
        }
        attacker.close().await;
    });
    host.commands
        .blocking_send(Command::SetMemberAccess {
            member: guest_key,
            revoked: false,
        })
        .unwrap();
    for handle in [&host, &neighbor] {
        event_matching(
            handle,
            |event| matches!(event, Event::MemberAccess(decisions) if decisions.iter().any(|decision| decision.member == guest_key && !decision.revoked && decision.generation == 2)),
        );
    }
    let old_restoration = AccessStore::load(&root.join("host"), &invite)
        .unwrap()
        .decision(guest_key)
        .unwrap();
    let restored = room::start(
        root.join("guest"),
        "Guest restored".into(),
        Some(invite.clone()),
        true,
    );
    assert_eq!(room::admission_tests::ready(&restored).1, guest_id);
    for handle in [&host, &neighbor, &restored] {
        room::admission_tests::members(handle, 3);
    }
    assert!(
        !AccessStore::load(&root.join("guest"), &invite)
            .unwrap()
            .is_revoked(guest_key)
    );
    host.commands
        .blocking_send(Command::SetMemberAccess {
            member: guest_key,
            revoked: true,
        })
        .unwrap();
    for handle in [&host, &neighbor] {
        event_matching(
            handle,
            |event| matches!(event, Event::MemberAccess(decisions) if decisions.iter().any(|decision| decision.member == guest_key && decision.revoked && decision.generation == 3)),
        );
    }
    event_matching(&restored, |event| matches!(event, Event::AccessRevoked));
    restored.stop_and_wait().unwrap();
    let identity = SecretKey::from_bytes(
        &std::fs::read(root.join("guest/identity.key"))
            .unwrap()
            .try_into()
            .unwrap(),
    );
    tokio::runtime::Runtime::new().unwrap().block_on(async {
        let attacker = room::loopback_endpoint_builder()
            .unwrap()
            .secret_key(identity)
            .bind()
            .await
            .unwrap();
        for address in [invite.host.clone(), neighbor_address] {
            let connection = attacker.connect(address, room::ALPN).await.unwrap();
            let (mut sender, mut receiver) = connection.open_bi().await.unwrap();
            room::protocol::write_wire(
                &mut sender,
                &RoomMessage::SecureHello {
                    admission_delegations: Vec::new(),
                    access_decisions: vec![old_restoration.clone()],
                    invitation: Box::new(invite.clone()),
                    member: Box::new(Member {
                        structured_calls: true,
                        name: "Guest".into(),
                        address: attacker.addr(),
                        presence: Presence::default(),
                        contact: None,
                    }),
                    permit: Some(old_permit.clone()),
                    grant: None,
                },
            )
            .await
            .unwrap();
            let RoomMessage::AccessRevoked(decision) = tokio::time::timeout(
                Duration::from_secs(4),
                room::protocol::read_wire(&mut receiver),
            )
            .await
            .unwrap()
            .unwrap() else {
                panic!("Stale restoration bypassed a newer revocation");
            };
            assert_eq!(decision.generation, 3);
            assert!(decision.revoked);
            connection.close(0u32.into(), b"done");
        }
        attacker.close().await;
    });
    for handle in [&host, &neighbor] {
        let _ = handle.commands.blocking_send(Command::Stop);
    }
    for handle in [&host, &neighbor] {
        handle.stop_and_wait().unwrap();
    }
}

#[test]
fn a_handshake_batch_never_persists_a_partial_or_conflicting_policy() {
    let (directory, authority, invitation, source) = fixture();
    let first = source
        .set(&authority, SecretKey::generate().public(), "First", true)
        .unwrap();
    let second = source
        .set(&authority, SecretKey::generate().public(), "Second", true)
        .unwrap();
    let receiver = AccessStore::load(&directory.join("receiver"), &invitation).unwrap();
    let mut corrupted = second.clone();
    corrupted.revoked = false;
    assert!(receiver.apply_many(vec![first.clone(), corrupted]).is_err());
    assert!(receiver.all().is_empty());
    assert!(!receiver.path.exists());
    let mut conflicting = first.clone();
    conflicting.name = "Conflicting name".into();
    conflicting.signature =
        URL_SAFE_NO_PAD.encode(authority.sign(&conflicting.signed_bytes()).to_bytes());
    assert!(
        receiver
            .apply_many(vec![first.clone(), conflicting])
            .is_err()
    );
    assert!(receiver.all().is_empty());
    assert!(!receiver.path.exists());
    assert_eq!(receiver.apply_many(vec![first, second]).unwrap().len(), 2);
    assert_eq!(
        AccessStore::load(&directory.join("receiver"), &invitation)
            .unwrap()
            .all()
            .len(),
        2
    );
}
#[test]
fn profile_access_restore_keeps_newer_local_decisions_and_rejects_modified_records() {
    let (directory, authority, invitation, source) = fixture();
    let member = SecretKey::generate().public();
    let denied = source.set(&authority, member, "Friend", true).unwrap();
    let exported = export_profile_access(&directory).unwrap();
    assert_eq!(exported, vec![denied]);
    let target = directory.join("imported");
    crate::networking::room::ProfilePolicies::prepare(&target, &exported, &[])
        .and_then(|policies| policies.write())
        .unwrap();
    let current = AccessStore::load(&target, &invitation).unwrap();
    assert!(current.is_revoked(member));
    current.set(&authority, member, "Friend", false).unwrap();
    crate::networking::room::ProfilePolicies::prepare(&target, &exported, &[])
        .and_then(|policies| policies.write())
        .unwrap();
    let reopened = AccessStore::load(&target, &invitation).unwrap();
    assert!(!reopened.is_revoked(member));
    assert_eq!(reopened.decision(member).unwrap().generation, 2);
    let mut modified = exported;
    modified[0].revoked = false;
    let invalid_target = directory.join("invalid");
    assert!(
        crate::networking::room::ProfilePolicies::prepare(&invalid_target, &modified, &[]).is_err()
    );
    assert!(!invalid_target.exists());
}
#[test]
#[cfg(windows)]
fn encrypted_profile_backup_keeps_signed_access_decisions_when_imported() {
    use crate::profile_keys::{self, Identity};

    let (directory, authority, invitation, source) = fixture();
    let member = SecretKey::generate().public();
    let decision = source.set(&authority, member, "Friend", true).unwrap();
    std::fs::write(directory.join("identity.key"), authority.to_bytes()).unwrap();
    std::fs::write(directory.join("contacts.key"), [7; 32]).unwrap();
    profile_keys::set_enabled(&directory, true).unwrap();
    let paths = crate::storage::DataPaths {
        root: directory.clone(),
        settings: directory.clone(),
        chats: directory.join("Chats"),
        files: directory.join("Files"),
    };
    let settings =
        serde_json::json!({"schema_version":1,"name":"Synthetic access backup"}).to_string();
    let password =
        || age::secrecy::SecretString::from("synthetic-access-backup-passphrase".to_owned());
    let backup = crate::profile_backup::export(&paths, &settings, password()).unwrap();
    let prepared = crate::profile_import::inspect(&backup, password()).unwrap();
    let target = directory.join("restored-profile");
    std::fs::create_dir_all(&target).unwrap();
    crate::profile_import::schedule(&target, &prepared).unwrap();
    assert_eq!(
        crate::profile_import::apply_pending(&target).unwrap(),
        crate::profile_import::ImportOutcome::Restored
    );
    assert!(
        AccessStore::load(&target, &invitation)
            .unwrap()
            .is_revoked(member)
    );
    assert_eq!(
        std::fs::read(target.join("identity.key")).unwrap(),
        authority.to_bytes()
    );

    let protected_target = directory.join("restored-protected-profile");
    std::fs::create_dir_all(&protected_target).unwrap();
    let previous_identity = [19; 32];
    std::fs::write(protected_target.join("identity.key"), previous_identity).unwrap();
    profile_keys::set_enabled(&protected_target, true).unwrap();
    let recovery = crate::profile_import::schedule(&protected_target, &prepared).unwrap();
    let journal = protected_target.join(crate::profile_import::SCHEDULED_PROFILE);
    assert!(
        std::fs::read(&journal)
            .unwrap()
            .starts_with(b"CampfireDPAPI\0")
    );
    assert_eq!(
        *profile_keys::read_key(&recovery, Identity::Room)
            .unwrap()
            .unwrap(),
        previous_identity
    );
    assert_ne!(
        std::fs::read(recovery.join("identity.key")).unwrap(),
        previous_identity
    );

    assert_eq!(
        crate::profile_import::apply_pending(&protected_target).unwrap(),
        crate::profile_import::ImportOutcome::Restored
    );
    assert!(!journal.exists());
    assert!(profile_keys::enabled(&protected_target).unwrap());
    for (identity, expected) in [
        (Identity::Room, authority.to_bytes()),
        (Identity::Contacts, [7; 32]),
    ] {
        assert_eq!(
            *profile_keys::read_key(&protected_target, identity)
                .unwrap()
                .unwrap(),
            expected
        );
        assert_ne!(
            std::fs::read(protected_target.join(identity.filename())).unwrap(),
            expected
        );
    }
    assert_eq!(
        AccessStore::load(&protected_target, &invitation)
            .unwrap()
            .decision(member),
        Some(decision)
    );
    let restored: serde_json::Value =
        serde_json::from_slice(&std::fs::read(protected_target.join("settings.json")).unwrap())
            .unwrap();
    assert_eq!(
        restored["schema_version"],
        crate::profile_settings::SETTINGS_SCHEMA_VERSION
    );
}

#[test]
fn startup_can_learn_a_newer_restoration_but_an_active_room_does_not_wait_on_revocation() {
    let now = std::time::Instant::now();
    let mut recovery = SelfAccessRecovery::new(now);
    assert!(recovery.waiting(now));
    assert!(recovery.waiting(now + std::time::Duration::from_secs(14)));
    assert!(!recovery.waiting(now + std::time::Duration::from_secs(15)));
    recovery.confirmed();
    assert!(!recovery.waiting(now));
}

#[test]
fn an_unavailable_backup_path_cannot_split_live_and_persisted_access_policy() {
    let (directory, creator, invitation, store) = fixture();
    std::fs::create_dir_all(store.path.with_extension("backup.json")).unwrap();
    let member = SecretKey::generate().public();
    let result = store.set(&creator, member, "Friend", true);
    let persisted = AccessStore::load(&directory, &invitation).unwrap();
    assert_eq!(
        store.is_revoked(member),
        persisted.is_revoked(member),
        "Policy diverged after {result:?}"
    );
    result.unwrap();
    assert!(store.is_revoked(member));
    assert_eq!(store.decision(member), persisted.decision(member));
    std::fs::remove_dir_all(directory).unwrap();
}
#[test]
#[cfg(windows)]
fn a_failed_authoritative_file_replacement_keeps_access_memory_and_disk_unchanged() {
    use std::os::windows::fs::OpenOptionsExt;
    let (directory, creator, invitation, store) = fixture();
    let member = SecretKey::generate().public();
    store.set(&creator, member, "Friend", true).unwrap();
    let previous = std::fs::read(&store.path).unwrap();
    let lock = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&store.path)
        .unwrap();
    assert!(store.set(&creator, member, "Friend", false).is_err());
    assert!(store.is_revoked(member));
    drop(lock);
    assert_eq!(std::fs::read(&store.path).unwrap(), previous);
    assert_eq!(
        AccessStore::load(&directory, &invitation)
            .unwrap()
            .decision(member),
        store.decision(member)
    );
    std::fs::remove_dir_all(directory).unwrap();
}
