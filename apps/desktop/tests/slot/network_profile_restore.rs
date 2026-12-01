use crate::profile_keys::{self, Identity};
use campfire_networking::room::{
    Invite, export_profile_access,
    profile_restore_fixture::{AccessStore, Delegations},
};
use iroh::SecretKey;
use std::path::PathBuf;

fn fixture(name: &str) -> (PathBuf, SecretKey, Invite) {
    let directory = crate::storage::initialize()
        .unwrap()
        .settings
        .join("Diagnostics")
        .join(format!("{name}-{}", campfire_infrastructure::random_id()));
    let authority = SecretKey::generate();
    let invitation = Invite::create(authority.public().into(), "x".repeat(43), &authority).unwrap();
    (directory, authority, invitation)
}

#[test]
fn encrypted_profile_backup_keeps_signed_access_decisions_when_imported() {
    let (directory, authority, invitation) = fixture("access");
    let source = AccessStore::load(&directory, &invitation).unwrap();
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
    let password = || zeroize::Zeroizing::new("synthetic-access-backup-passphrase".to_owned());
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
            std::fs::read(protected_target.join(profile_keys::filename(identity))).unwrap(),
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
fn encrypted_profile_restore_preserves_delegations_access_policy_and_windows_key_protection() {
    let (directory, creator, invite) = fixture("delegations");
    let store = Delegations::load(&directory, &invite).unwrap();
    let organizer = SecretKey::generate().public();
    let granted = store.set(&creator, organizer, "Organizer", true).unwrap();
    let access = AccessStore::load(&directory, &invite).unwrap();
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
    let password = || zeroize::Zeroizing::new("synthetic-delegation-backup-passphrase".to_owned());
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
    assert!(export_profile_access(&late_target).unwrap().is_empty());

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
        AccessStore::load(&target, &invite)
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
