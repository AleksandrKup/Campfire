use super::*;
fn fixture() -> (PathBuf, SecretKey, Invite, Delegations, PublicKey) {
    let directory = crate::storage::DataPaths::initialize()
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
