use anyhow::{Context, Result, ensure};
use campfire_infrastructure::profile_backup::{
    self as backup, DecodedProfile, MAX_PROFILE_PLAINTEXT_BYTES,
};
use std::{fs, path::Path};
use zeroize::Zeroizing;

use crate::networking::room::{AccessDecision, AdmissionDelegation};
use crate::profile_keys::{self, Identity};
pub(crate) use campfire_infrastructure::profile_keys::{PENDING_PROFILE, SCHEDULED_PROFILE};

type Payload<'a> = DecodedProfile<'a, AccessDecision, AdmissionDelegation>;

pub(crate) struct PreparedProfile {
    payload: Zeroizing<String>,
    pub(crate) name: String,
    pub(crate) room_identity: String,
    pub(crate) contacts_identity: String,
}

impl PreparedProfile {
    fn validate(payload: Zeroizing<String>) -> Result<Self> {
        let decoded = decode(&payload)?;
        let name = crate::profile_settings::validate_import(decoded.settings.get())?;
        let room_identity = campfire_networking::identity::peer_id(&decoded.room_key).to_string();
        let contacts_identity =
            campfire_networking::identity::peer_id(&decoded.contacts_key).to_string();
        drop(decoded);
        Ok(Self {
            payload,
            name,
            room_identity,
            contacts_identity,
        })
    }
}

fn decode(payload: &str) -> Result<Payload<'_>> {
    let decoded: Payload<'_> = backup::decode(payload)?;
    crate::networking::room::validate_profile_access(&decoded.access_decisions)?;
    crate::networking::room::validate_profile_delegations(&decoded.admission_delegations)?;
    Ok(decoded)
}

/// Decrypt and authenticate the entire stream before exposing a preview.
pub(crate) fn inspect(path: &Path, password: Zeroizing<String>) -> Result<PreparedProfile> {
    PreparedProfile::validate(backup::read_authenticated(path, password)?)
}

/// The running session keeps its old identity until it exits. A complete journal
/// is committed only after the previous profile has been preserved.
pub(crate) fn schedule(directory: &Path, prepared: &PreparedProfile) -> Result<std::path::PathBuf> {
    let payload = decode(&prepared.payload)?;
    crate::profile_settings::validate_import(payload.settings.get())?;
    crate::networking::room::ProfilePolicies::prepare(
        directory,
        &payload.access_decisions,
        &payload.admission_delegations,
    )?;
    let scheduled = directory.join(SCHEDULED_PROFILE);
    ensure!(
        !scheduled.try_exists()? && !directory.join(PENDING_PROFILE).try_exists()?,
        "Восстановление уже запланировано. Перезапустите Campfire"
    );
    let recovery = directory.join("Recovery").join(format!(
        "profile-before-import-{}",
        crate::identifiers::random_id()
    ));
    fs::create_dir_all(&recovery).context("Не удалось сохранить прежний профиль")?;
    for filename in ["settings.json", "settings.backup.json"] {
        let source = directory.join(filename);
        match fs::read(&source) {
            Ok(bytes) => {
                crate::storage::write_atomically(&recovery.join(filename), &Zeroizing::new(bytes))?
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error).context("Не удалось сохранить прежний профиль"),
        }
    }
    for identity in [Identity::Room, Identity::Contacts] {
        if let Some(key) = profile_keys::read_key(directory, identity)? {
            profile_keys::write_secret_file(
                directory,
                &recovery.join(profile_keys::filename(identity)),
                &key[..],
            )?;
        }
    }
    profile_keys::write_secret_file(directory, &scheduled, prepared.payload.as_bytes())
        .context("Не удалось запланировать восстановление")?;
    Ok(recovery)
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ImportOutcome {
    Idle,
    Restored,
    KeptCurrent(String),
}

/// Run under the instance lock before opening endpoints. A scheduled import has
/// made no profile changes. Once promoted to the old journal name, a failed
/// write must be replayed before the app can use either identity.
pub(crate) fn apply_pending(directory: &Path) -> Result<ImportOutcome> {
    let journal = directory.join(PENDING_PROFILE);
    let scheduled = directory.join(SCHEDULED_PROFILE);
    let committing = journal.try_exists()?;
    ensure!(
        !committing || !scheduled.try_exists()?,
        "Найдены два журнала восстановления профиля"
    );
    let source = if committing { &journal } else { &scheduled };
    let Some(bytes) = profile_keys::read_secret_file(source, MAX_PROFILE_PLAINTEXT_BYTES as usize)
        .context("Журнал восстановления недоступен")?
    else {
        return Ok(ImportOutcome::Idle);
    };
    let text = std::str::from_utf8(&bytes).context("Журнал восстановления повреждён")?;
    let payload = decode(text)?;
    crate::profile_settings::validate_import(payload.settings.get())?;
    let mut settings: serde_json::Value = serde_json::from_str(payload.settings.get())?;
    settings["schema_version"] = crate::profile_settings::SETTINGS_SCHEMA_VERSION.into();
    let settings = Zeroizing::new(serde_json::to_vec(&settings)?);
    let policies = crate::networking::room::ProfilePolicies::prepare(
        directory,
        &payload.access_decisions,
        &payload.admission_delegations,
    );
    let policies = match policies {
        Ok(policies) => policies,
        Err(error) if !committing => {
            // Nothing has been written. The encrypted backup chosen by the user stays intact.
            fs::remove_file(&scheduled)
                .context("Не удалось отменить запланированное восстановление")?;
            return Ok(ImportOutcome::KeptCurrent(format!(
                "Восстановление отменено. Сохранён текущий профиль. {error:#}"
            )));
        }
        Err(error) => return Err(error),
    };
    if !committing {
        fs::rename(&scheduled, &journal).context("Не удалось начать восстановление профиля")?;
    }
    policies.write()?;
    for (identity, key) in [
        (Identity::Room, &payload.room_key),
        (Identity::Contacts, &payload.contacts_key),
    ] {
        profile_keys::write_secret_file(directory, &directory.join(profile_keys::filename(identity)), key)
            .context("Восстановление ключей не завершено. Проверьте доступ к DataCampfire и перезапустите Campfire")?;
    }
    for filename in ["settings.json", "settings.backup.json"] {
        crate::storage::write_atomically(&directory.join(filename), &settings)
            .context("Восстановление не завершено. Освободите место и проверьте доступ к DataCampfire, затем запустите Campfire снова")?;
    }
    fs::remove_file(&journal).context("Не удалось завершить восстановление профиля")?;
    Ok(ImportOutcome::Restored)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::DataPaths;

    #[test]
    #[cfg(windows)]
    fn restoring_a_portable_copy_preserves_enabled_windows_key_protection() -> Result<()> {
        let directory = crate::storage::initialize()?.settings.join(format!(
            "protected-import-{}",
            crate::identifiers::random_id()
        ));
        fs::create_dir_all(&directory)?;
        fs::write(
            directory.join(profile_keys::filename(Identity::Room)),
            [51; 32],
        )?;
        fs::write(
            directory.join(profile_keys::filename(Identity::Contacts)),
            [53; 32],
        )?;
        profile_keys::set_enabled(&directory, true)?;

        let imported_room = [61; 32];
        let imported_contacts = [63; 32];
        let source = serde_json::json!({
            "format": "campfire-profile",
            "version": 1,
            "settings": {"name": "Restored profile"},
            "room_key": imported_room,
            "contacts_key": imported_contacts,
        });
        let prepared = PreparedProfile::validate(Zeroizing::new(source.to_string()))?;
        let recovery = schedule(&directory, &prepared)?;
        assert_ne!(
            fs::read(directory.join(SCHEDULED_PROFILE))?,
            source.to_string().as_bytes()
        );
        assert_eq!(
            *profile_keys::read_key(&recovery, Identity::Room)?.unwrap(),
            [51; 32]
        );
        assert_ne!(
            fs::read(recovery.join(profile_keys::filename(Identity::Room)))?,
            [51; 32]
        );
        assert_eq!(apply_pending(&directory)?, ImportOutcome::Restored);
        assert!(!directory.join(SCHEDULED_PROFILE).exists());
        assert!(profile_keys::enabled(&directory)?);
        assert_eq!(
            *profile_keys::read_key(&directory, Identity::Room)?.unwrap(),
            imported_room
        );
        assert_eq!(
            *profile_keys::read_key(&directory, Identity::Contacts)?.unwrap(),
            imported_contacts
        );
        assert_ne!(
            fs::read(directory.join(profile_keys::filename(Identity::Room)))?,
            imported_room
        );
        assert_ne!(
            fs::read(directory.join(profile_keys::filename(Identity::Contacts)))?,
            imported_contacts
        );
        fs::remove_dir_all(directory)?;
        Ok(())
    }

    #[test]
    fn authenticated_import_preserves_old_profile_and_applies_only_on_next_start() -> Result<()> {
        let root = crate::storage::test_fixture_root()
            .join(format!("profile-import-{}", rand::random::<u64>()));
        let paths = DataPaths {
            settings: root.join("Settings"),
            chats: root.join("Chats"),
            files: root.join("Files"),
            root,
        };
        fs::create_dir_all(&paths.settings)?;
        fs::create_dir_all(&paths.chats)?;
        fs::create_dir_all(&paths.files)?;
        fs::write(paths.chats.join("history.jsonl"), b"keep-chat")?;
        fs::write(paths.files.join("attachment.bin"), b"keep-file")?;
        fs::write(paths.settings.join("identity.key"), [11; 32])?;
        fs::write(paths.settings.join("contacts.key"), [13; 32])?;
        let password = || Zeroizing::new("synthetic-import-password".to_owned());
        let backup = crate::profile_backup::export(
            &paths,
            r#"{"name":"Восстановленный профиль","voice_volumes":{"friend":170}}"#,
            password(),
        )?;
        fs::write(paths.settings.join("identity.key"), [21; 32])?;
        fs::write(paths.settings.join("contacts.key"), [23; 32])?;
        fs::write(
            paths.settings.join("settings.json"),
            br#"{"name":"current"}"#,
        )?;
        assert!(inspect(&backup, Zeroizing::new("incorrect-password".to_owned())).is_err());
        let mut damaged = fs::read(&backup)?;
        *damaged.last_mut().unwrap() ^= 1;
        let damaged_path = paths.root.join("damaged.age");
        fs::write(&damaged_path, damaged)?;
        assert!(inspect(&damaged_path, password()).is_err());
        let mut excessive_work = fs::read(&backup)?;
        let factor = excessive_work
            .windows(4)
            .position(|bytes| bytes == b" 18\n")
            .context("Missing export work factor")?;
        excessive_work[factor + 1..factor + 3].copy_from_slice(b"21");
        let expensive_path = paths.root.join("excessive-work.age");
        fs::write(&expensive_path, excessive_work)?;
        let failure = inspect(&expensive_path, password())
            .err()
            .context("Expected work factor rejection")?;
        assert!(failure.to_string().contains("Сложность шифрования"));
        assert!(!paths.settings.join(SCHEDULED_PROFILE).exists());
        let prepared = inspect(&backup, password())?;
        assert_eq!(prepared.name, "Восстановленный профиль");
        assert_eq!(
            prepared.room_identity,
            campfire_networking::identity::SecretKey::from_bytes(&[11; 32])
                .public()
                .to_string()
        );
        assert_eq!(
            prepared.contacts_identity,
            campfire_networking::identity::SecretKey::from_bytes(&[13; 32])
                .public()
                .to_string()
        );
        let recovery = schedule(&paths.settings, &prepared)?;
        assert!(schedule(&paths.settings, &prepared).is_err());
        assert_eq!(fs::read(paths.settings.join("identity.key"))?, [21; 32]);
        assert_eq!(fs::read(recovery.join("contacts.key"))?, [23; 32]);
        assert_eq!(apply_pending(&paths.settings)?, ImportOutcome::Restored);
        assert_eq!(apply_pending(&paths.settings)?, ImportOutcome::Idle);
        assert_eq!(fs::read(paths.settings.join("identity.key"))?, [11; 32]);
        assert_eq!(fs::read(paths.settings.join("contacts.key"))?, [13; 32]);
        let restored: serde_json::Value =
            serde_json::from_slice(&fs::read(paths.settings.join("settings.json"))?)?;
        assert_eq!(restored["voice_volumes"]["friend"], 170);
        assert_eq!(
            fs::read(paths.settings.join("settings.json"))?,
            fs::read(paths.settings.join("settings.backup.json"))?
        );
        assert_eq!(fs::read(paths.chats.join("history.jsonl"))?, b"keep-chat");
        assert_eq!(fs::read(paths.files.join("attachment.bin"))?, b"keep-file");
        fs::remove_dir_all(paths.root)?;
        Ok(())
    }

    #[test]
    fn interrupted_transaction_is_replayed_and_invalid_profiles_do_not_write_keys() -> Result<()> {
        let directory = crate::storage::test_fixture_root()
            .join(format!("profile-journal-{}", rand::random::<u64>()));
        fs::create_dir_all(&directory)?;
        let payload = serde_json::json!({"format":"campfire-profile","version":1,"settings":{"schema_version":crate::profile_settings::SETTINGS_SCHEMA_VERSION + 1},"room_key":vec![7;32],"contacts_key":vec![9;32]});
        fs::write(
            directory.join(PENDING_PROFILE),
            serde_json::to_vec(&payload)?,
        )?;
        assert!(apply_pending(&directory).is_err());
        assert!(!directory.join("identity.key").exists());
        let mut valid = payload;
        valid["settings"]["schema_version"] = 1.into();
        fs::write(directory.join(PENDING_PROFILE), serde_json::to_vec(&valid)?)?;
        fs::create_dir(directory.join("contacts.key"))?;
        assert!(apply_pending(&directory).is_err());
        assert!(directory.join(PENDING_PROFILE).is_file());
        fs::remove_dir(directory.join("contacts.key"))?;
        assert_eq!(apply_pending(&directory)?, ImportOutcome::Restored);
        assert_eq!(fs::read(directory.join("contacts.key"))?, [9; 32]);
        for filename in ["settings.json", "settings.backup.json"] {
            let settings: serde_json::Value =
                serde_json::from_slice(&fs::read(directory.join(filename))?)?;
            assert_eq!(
                settings["schema_version"],
                crate::profile_settings::SETTINGS_SCHEMA_VERSION
            );
        }
        fs::remove_dir_all(directory)?;
        Ok(())
    }
}
