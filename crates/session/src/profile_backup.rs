use crate::{
    profile_keys::{self, Identity},
    storage::DataPaths,
};
use anyhow::{Context, Result};
use campfire_infrastructure::profile_backup::{self as backup, ExportPassword, ExportProfile};
use std::path::PathBuf;
use zeroize::Zeroizing;

pub fn export(
    paths: &DataPaths,
    settings_json: &str,
    passphrase: Zeroizing<String>,
) -> Result<PathBuf> {
    let passphrase = ExportPassword::new(passphrase)?;
    with_profile(paths, settings_json, |payload| {
        backup::export(&paths.root, payload, passphrase)
    })
}

pub(crate) fn with_profile<T>(
    paths: &DataPaths,
    settings_json: &str,
    consume: impl FnOnce(
        &ExportProfile<
            '_,
            campfire_networking::room::AccessDecision,
            campfire_networking::room::AdmissionDelegation,
        >,
    ) -> Result<T>,
) -> Result<T> {
    let settings = serde_json::from_str(settings_json).context("Не удалось прочитать настройки")?;
    let room_key = profile_keys::read_key(&paths.settings, Identity::Room)?
        .context("Ключ комнаты недоступен. Создайте комнату или войдите в существующую")?;
    let contacts_key = profile_keys::read_key(&paths.settings, Identity::Contacts)?
        .context("Ключ контактов недоступен")?;
    let access_decisions = campfire_networking::room::export_profile_access(&paths.settings)?;
    let admission_delegations =
        campfire_networking::room::export_profile_delegations(&paths.settings)?;
    let payload = ExportProfile::new(
        settings,
        &room_key,
        &contacts_key,
        &access_decisions,
        &admission_delegations,
    );
    consume(&payload)
}
