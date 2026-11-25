#[cfg(test)]
use crate::{
    profile_keys::{self, Identity},
    storage::DataPaths,
};
#[cfg(test)]
use age::secrecy::{ExposeSecret, SecretString};
#[cfg(test)]
use anyhow::{Context, Result, ensure};
#[cfg(test)]
use serde::Serialize;
#[cfg(test)]
use serde_json::value::RawValue;
#[cfg(test)]
use std::{fs, path::PathBuf};

#[cfg(test)]
const FORMAT_VERSION: u32 = 3;
pub(crate) const MAX_PROFILE_PLAINTEXT_BYTES: u64 = 16 * 1024 * 1024;
// The encrypted stream adds an age header and authentication tags to the payload.
pub(crate) const MAX_PROFILE_CIPHERTEXT_BYTES: u64 = MAX_PROFILE_PLAINTEXT_BYTES + 64 * 1024;
pub(crate) const MAX_SCRYPT_WORK_FACTOR: u8 = 20;
#[cfg(test)]
const EXPORT_SCRYPT_WORK_FACTOR: u8 = 18;

#[cfg(test)]
struct BoundedSizeCounter {
    written: u64,
}

#[cfg(test)]
impl std::io::Write for BoundedSizeCounter {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if bytes.len() as u64 > MAX_PROFILE_PLAINTEXT_BYTES.saturating_sub(self.written) {
            return Err(std::io::Error::other(
                "Размер профиля превышает 16 МиБ. Копия не создана",
            ));
        }
        self.written += bytes.len() as u64;
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
#[derive(Serialize)]
struct BackupPayload<'a> {
    format: &'static str,
    version: u32,
    settings: &'a RawValue,
    room_key: &'a [u8; 32],
    contacts_key: &'a [u8; 32],
    access_decisions: &'a [crate::networking::room::AccessDecision],
    admission_delegations: &'a [crate::networking::room::AdmissionDelegation],
}

#[cfg(test)]
pub(crate) fn valid_passphrase(passphrase: &str) -> bool {
    passphrase.trim().chars().count() >= 12
}

#[cfg(test)]
pub(crate) fn export(
    paths: &DataPaths,
    settings_json: &str,
    passphrase: SecretString,
) -> Result<PathBuf> {
    ensure!(
        valid_passphrase(passphrase.expose_secret()),
        "Пароль резервной копии должен содержать не менее 12 символов"
    );
    let settings = serde_json::from_str(settings_json).context("Не удалось прочитать настройки")?;
    let room_key = profile_keys::read_key(&paths.settings, Identity::Room)?
        .context("Ключ комнаты недоступен. Создайте комнату или войдите в существующую")?;
    let contacts_key = profile_keys::read_key(&paths.settings, Identity::Contacts)?
        .context("Ключ контактов недоступен")?;
    let access_decisions = crate::networking::room::export_profile_access(&paths.settings)?;
    let admission_delegations =
        crate::networking::room::export_profile_delegations(&paths.settings)?;
    let payload = BackupPayload {
        format: "campfire-profile",
        version: FORMAT_VERSION,
        settings,
        room_key: &room_key,
        contacts_key: &contacts_key,
        access_decisions: &access_decisions,
        admission_delegations: &admission_delegations,
    };
    // Count the exact serialized payload without retaining a plaintext copy.
    // Reject a profile the importer cannot accept before running the KDF.
    serde_json::to_writer(BoundedSizeCounter { written: 0 }, &payload)
        .context("Не удалось подготовить резервную копию")?;
    let mut recipient = age::scrypt::Recipient::new(passphrase);
    recipient.set_work_factor(EXPORT_SCRYPT_WORK_FACTOR);
    let encryptor =
        age::Encryptor::with_recipients(std::iter::once(&recipient as &dyn age::Recipient))
            .context("Не удалось подготовить шифрование")?;
    let mut encrypted = encryptor
        .wrap_output(Vec::new())
        .context("Не удалось начать шифрование")?;
    serde_json::to_writer(&mut encrypted, &payload).context("Не удалось зашифровать профиль")?;
    let ciphertext = encrypted
        .finish()
        .context("Не удалось завершить шифрование")?;
    ensure!(
        ciphertext.len() as u64 <= MAX_PROFILE_CIPHERTEXT_BYTES,
        "Зашифрованная копия превышает поддерживаемый размер. Копия не создана"
    );

    let directory = paths.root.join("Backups");
    fs::create_dir_all(&directory).context("Не удалось создать папку резервных копий")?;
    let timestamp = jiff::Timestamp::now().as_second();
    let path = loop {
        let nonce: u64 = rand::random();
        let candidate = directory.join(format!("Campfire-profile-{timestamp}-{nonce:016x}.age"));
        if !candidate
            .try_exists()
            .context("Не удалось проверить имя резервной копии")?
        {
            break candidate;
        }
    };
    crate::storage::write_atomically(&path, &ciphertext)
        .context("Не удалось сохранить резервную копию")?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn size_boundary_exports_a_restorable_copy_and_rejects_one_more_byte() -> Result<()> {
        let root = crate::storage::test_fixture_root()
            .join(format!("backup-limit-{}", rand::random::<u64>()));
        let paths = DataPaths {
            settings: root.join("Settings"),
            chats: root.join("Chats"),
            files: root.join("Files"),
            root,
        };
        fs::create_dir_all(&paths.settings)?;
        fs::write(paths.settings.join("identity.key"), [31; 32])?;
        fs::write(paths.settings.join("contacts.key"), [33; 32])?;
        let settings = r#"{"name":"Boundary","padding":""}"#;
        let payload = BackupPayload {
            format: "campfire-profile",
            version: FORMAT_VERSION,
            settings: serde_json::from_str(settings)?,
            room_key: &[31; 32],
            contacts_key: &[33; 32],
            access_decisions: &[],
            admission_delegations: &[],
        };
        let mut counter = BoundedSizeCounter { written: 0 };
        serde_json::to_writer(&mut counter, &payload)?;
        let padding = "x".repeat((MAX_PROFILE_PLAINTEXT_BYTES - counter.written) as usize);
        let mut large_settings = format!(r#"{{"name":"Boundary","padding":"{padding}"}}"#);
        let password = || SecretString::from("synthetic-size-limit-password".to_owned());
        let path = export(&paths, &large_settings, password())?;
        let size = fs::metadata(&path)?.len();
        assert!(size > MAX_PROFILE_PLAINTEXT_BYTES && size <= MAX_PROFILE_CIPHERTEXT_BYTES);
        assert_eq!(
            crate::profile_import::inspect(&path, password())?.name,
            "Boundary"
        );
        large_settings.insert(large_settings.len() - 2, 'x');
        assert!(export(&paths, &large_settings, password()).is_err());
        assert_eq!(fs::read_dir(paths.root.join("Backups"))?.count(), 1);
        fs::remove_dir_all(paths.root)?;
        Ok(())
    }

    #[test]
    fn encrypted_backup_recovers_profile_and_rejects_another_password() -> Result<()> {
        let root = crate::storage::test_fixture_root()
            .join(format!("backup-test-{}", rand::random::<u64>()));
        let paths = DataPaths {
            settings: root.join("Settings"),
            chats: root.join("Chats"),
            files: root.join("Files"),
            root,
        };
        fs::create_dir_all(&paths.settings)?;
        fs::write(paths.settings.join("identity.key"), [41; 32])?;
        fs::write(paths.settings.join("contacts.key"), [43; 32])?;
        let passphrase = || SecretString::from("synthetic-test-passphrase".to_owned());
        let path = export(&paths, r#"{"name":"fixture-profile"}"#, passphrase())?;
        let ciphertext = fs::read(&path)?;
        assert!(path.starts_with(paths.root.join("Backups")));
        assert_eq!(fs::read_dir(paths.root.join("Backups"))?.count(), 1);
        assert!(
            !ciphertext
                .windows(15)
                .any(|part| part == b"fixture-profile")
        );
        let for_test = age::scrypt::Identity::new(passphrase());
        let plaintext = age::decrypt(&for_test, &ciphertext)?;
        let payload: serde_json::Value = serde_json::from_slice(&plaintext)?;
        assert_eq!(payload["format"], "campfire-profile");
        assert_eq!(payload["version"], FORMAT_VERSION);
        assert_eq!(payload["settings"]["name"], "fixture-profile");
        assert_eq!(payload["room_key"], serde_json::to_value([41; 32])?);
        assert_eq!(payload["contacts_key"], serde_json::to_value([43; 32])?);
        let wrong =
            age::scrypt::Identity::new(SecretString::from("another-test-passphrase".to_owned()));
        assert!(age::decrypt(&wrong, &ciphertext).is_err());
        fs::remove_dir_all(&paths.root)?;
        Ok(())
    }
}
