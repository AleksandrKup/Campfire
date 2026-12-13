use anyhow::{Context, Result, ensure};
use campfire_infrastructure::profile_backup::{
    self as backup, DecodedProfile, MAX_PROFILE_PLAINTEXT_BYTES,
};
use std::{fs, path::Path};
use zeroize::Zeroizing;

use crate::profile_keys::{self, Identity};
pub use campfire_infrastructure::profile_keys::{PENDING_PROFILE, SCHEDULED_PROFILE};
use campfire_networking::room::{AccessDecision, AdmissionDelegation};

pub(crate) type Payload<'a> = DecodedProfile<'a, AccessDecision, AdmissionDelegation>;

pub struct PreparedProfile {
    payload: Zeroizing<String>,
    pub name: String,
    pub room_identity: String,
    pub contacts_identity: String,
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

pub(crate) fn decode(payload: &str) -> Result<Payload<'_>> {
    let decoded: Payload<'_> = backup::decode(payload)?;
    campfire_networking::room::validate_profile_access(&decoded.access_decisions)?;
    campfire_networking::room::validate_profile_delegations(&decoded.admission_delegations)?;
    Ok(decoded)
}

/// Decrypt and authenticate the entire stream before exposing a preview.
pub fn inspect(path: &Path, password: Zeroizing<String>) -> Result<PreparedProfile> {
    PreparedProfile::validate(backup::read_authenticated(path, password)?)
}

/// The running session keeps its old identity until it exits. A complete journal
/// is committed only after the previous profile has been preserved.
pub fn schedule(directory: &Path, prepared: &PreparedProfile) -> Result<std::path::PathBuf> {
    let payload = decode(&prepared.payload)?;
    crate::profile_settings::validate_import(payload.settings.get())?;
    campfire_networking::room::ProfilePolicies::prepare(
        directory,
        &payload.access_decisions,
        &payload.admission_delegations,
    )?;
    let scheduled = directory.join(SCHEDULED_PROFILE);
    ensure!(
        !scheduled.try_exists()? && !directory.join(PENDING_PROFILE).try_exists()?,
        "Восстановление уже запланировано. Перезапустите Campfire"
    );
    let recovery = preserve_current(directory)?;
    profile_keys::write_secret_file(directory, &scheduled, prepared.payload.as_bytes())
        .context("Не удалось запланировать восстановление")?;
    Ok(recovery)
}

pub(crate) fn preserve_current(directory: &Path) -> Result<std::path::PathBuf> {
    let recovery = directory.join("Recovery").join(format!(
        "profile-before-import-{}",
        campfire_infrastructure::random_id()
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
    Ok(recovery)
}

#[derive(Debug, PartialEq, Eq)]
pub enum ImportOutcome {
    Idle,
    Restored,
    KeptCurrent(String),
}

/// Run under the instance lock before opening endpoints. A scheduled import has
/// made no profile changes. Once promoted to the old journal name, a failed
/// write must be replayed before the app can use either identity.
pub fn apply_pending(directory: &Path) -> Result<ImportOutcome> {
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
    let policies = campfire_networking::room::ProfilePolicies::prepare(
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
            return Ok(ImportOutcome::KeptCurrent(format!("{error:#}")));
        }
        Err(error) => return Err(error),
    };
    if !committing {
        fs::rename(&scheduled, &journal).context("Не удалось начать восстановление профиля")?;
    }
    policies.write()?;
    install(directory, &payload, &settings)?;
    fs::remove_file(&journal).context("Не удалось завершить восстановление профиля")?;
    Ok(ImportOutcome::Restored)
}

pub(crate) fn install(directory: &Path, payload: &Payload<'_>, settings: &[u8]) -> Result<()> {
    for (identity, key) in [
        (Identity::Room, &payload.room_key),
        (Identity::Contacts, &payload.contacts_key),
    ] {
        profile_keys::write_secret_file(directory, &directory.join(profile_keys::filename(identity)), key)
            .context("Восстановление ключей не завершено. Проверьте доступ к DataCampfire и перезапустите Campfire")?;
    }
    for filename in ["settings.json", "settings.backup.json"] {
        crate::storage::write_atomically(&directory.join(filename), settings)
            .context("Восстановление не завершено. Освободите место и проверьте доступ к DataCampfire, затем запустите Campfire снова")?;
    }
    Ok(())
}
