use super::*;

#[test]
fn windows_protection_preserves_active_and_recovery_keys_and_the_pending_import() -> Result<()> {
    let directory = isolated_directory()?;
    let recovery = directory.join("Recovery/profile-before-import-synthetic");
    fs::create_dir_all(&recovery)?;
    let room = load_or_create(&directory, Identity::Room)?.public();
    let contacts = load_or_create(&directory, Identity::Contacts)?.public();
    let room_path = directory.join(Identity::Room.filename());
    let contacts_path = directory.join(Identity::Contacts.filename());
    let recovery_path = recovery.join(Identity::Room.filename());
    let journal = directory.join(crate::profile_import::PENDING_PROFILE);
    fs::write(&recovery_path, [51; 32])?;
    fs::write(&journal, b"Synthetic profile import")?;
    let scheduled = directory.join(crate::profile_import::SCHEDULED_PROFILE);
    fs::write(&scheduled, b"Scheduled fixture")?;

    set_enabled(&directory, true)?;
    assert!(enabled(&directory)?);
    for path in [
        &room_path,
        &contacts_path,
        &recovery_path,
        &journal,
        &scheduled,
    ] {
        assert!(fs::read(path)?.starts_with(HEADER));
    }
    assert_eq!(load_or_create(&directory, Identity::Room)?.public(), room);
    assert_eq!(
        load_or_create(&directory, Identity::Contacts)?.public(),
        contacts
    );
    assert_eq!(*read_key(&recovery, Identity::Room)?.unwrap(), [51; 32]);
    assert_eq!(
        &read_secret_file(&journal, 4096)?.unwrap()[..],
        b"Synthetic profile import"
    );

    set_enabled(&directory, false)?;
    assert!(!enabled(&directory)?);
    assert_eq!(fs::read(room_path)?.len(), KEY_BYTES);
    assert_eq!(fs::read(contacts_path)?.len(), KEY_BYTES);
    assert_eq!(fs::read(recovery_path)?, [51; 32]);
    assert_eq!(fs::read(journal)?, b"Synthetic profile import");
    assert_eq!(fs::read(scheduled)?, b"Scheduled fixture");
    fs::remove_dir_all(directory)?;
    Ok(())
}

#[test]
fn a_partial_migration_resumes_and_corruption_never_generates_a_replacement_key() -> Result<()> {
    let directory = isolated_directory()?;
    let room = load_or_create(&directory, Identity::Room)?.public();
    write_policy(&directory, true)?;
    let room_path = directory.join(Identity::Room.filename());
    assert_eq!(fs::read(&room_path)?.len(), KEY_BYTES);
    resume(&directory)?;
    assert!(fs::read(&room_path)?.starts_with(HEADER));
    assert_eq!(load_or_create(&directory, Identity::Room)?.public(), room);
    load_or_create(&directory, Identity::Contacts)?;
    assert!(fs::read(directory.join(Identity::Contacts.filename()))?.starts_with(HEADER));
    let mut damaged = fs::read(&room_path)?;
    *damaged.last_mut().unwrap() ^= 0x01;
    fs::write(&room_path, &damaged)?;
    assert!(load_or_create(&directory, Identity::Room).is_err());
    assert_eq!(fs::read(&room_path)?, damaged);
    fs::remove_dir_all(directory)?;
    Ok(())
}

#[test]
fn altered_or_missing_policy_never_writes_an_existing_protected_key_in_plaintext() -> Result<()> {
    let directory = isolated_directory()?;
    let room = load_or_create(&directory, Identity::Room)?.public();
    set_enabled(&directory, true)?;
    let key_path = directory.join(Identity::Room.filename());
    let protected_key = fs::read(&key_path)?;
    let marker = directory.join(POLICY_FILE);

    fs::write(&marker, PORTABLE)?;
    assert!(resume(&directory).is_err());
    assert_eq!(fs::read(&key_path)?, protected_key);
    fs::remove_file(&marker)?;
    resume(&directory)?;
    assert!(enabled(&directory)?);
    assert_eq!(fs::read(&key_path)?, protected_key);
    assert_eq!(load_or_create(&directory, Identity::Room)?.public(), room);
    load_or_create(&directory, Identity::Contacts)?;
    assert!(fs::read(directory.join(Identity::Contacts.filename()))?.starts_with(HEADER));
    fs::remove_dir_all(directory)?;
    Ok(())
}

#[test]
fn truncated_dpapi_key_cannot_replace_identity() -> Result<()> {
    let directory = isolated_directory()?;
    let original = load_or_create(&directory, Identity::Room)?.public();
    set_enabled(&directory, true)?;
    let key_path = directory.join(Identity::Room.filename());
    let envelope = fs::read(&key_path)?;
    let truncated = &envelope[..KEY_BYTES];
    fs::write(&key_path, truncated)?;

    assert!(load_or_create(&directory, Identity::Room).is_err());
    assert_eq!(fs::read(&key_path)?, truncated);

    fs::write(&key_path, envelope)?;
    assert_eq!(
        load_or_create(&directory, Identity::Room)?.public(),
        original
    );
    fs::remove_dir_all(directory)?;
    Ok(())
}

#[test]
fn startup_rejects_truncated_dpapi_key_even_without_a_policy_file() -> Result<()> {
    let directory = isolated_directory()?;
    let original = load_or_create(&directory, Identity::Contacts)?.public();
    set_enabled(&directory, true)?;
    let key_path = directory.join(Identity::Contacts.filename());
    let policy_path = directory.join(POLICY_FILE);
    let envelope = fs::read(&key_path)?;
    let truncated = &envelope[..KEY_BYTES];
    fs::write(&key_path, truncated)?;
    let previous_policy = fs::read(&policy_path)?;

    assert!(resume(&directory).is_err());
    assert_eq!(fs::read(&key_path)?, truncated);
    assert_eq!(fs::read(&policy_path)?, previous_policy);

    fs::remove_file(&policy_path)?;
    assert!(resume(&directory).is_err());
    assert_eq!(fs::read(&key_path)?, truncated);
    assert!(!policy_path.exists());

    fs::write(&key_path, envelope)?;
    resume(&directory)?;
    assert_eq!(
        load_or_create(&directory, Identity::Contacts)?.public(),
        original
    );
    assert!(enabled(&directory)?);
    fs::remove_dir_all(directory)?;
    Ok(())
}

fn isolated_directory() -> Result<PathBuf> {
    let directory = crate::storage::DataPaths::initialize()?
        .settings
        .join(format!(
            "key-fixture-{}",
            crate::networking::room::random_id()
        ));
    fs::create_dir_all(&directory)?;
    Ok(directory)
}
