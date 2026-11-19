use crate::storage::DataPaths;
use age::secrecy::{ExposeSecret, SecretString};
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use serde_json::value::RawValue;
use std::{
    fs::{self, File},
    io::Read,
    path::{Path, PathBuf},
};
use zeroize::Zeroizing;

const FORMAT_VERSION: u32 = 1;

#[derive(Serialize)]
struct BackupPayload<'a> {
    format: &'static str,
    version: u32,
    settings: &'a RawValue,
    room_key: &'a [u8; 32],
    contacts_key: &'a [u8; 32],
}

pub(crate) fn valid_passphrase(passphrase: &str) -> bool {
    passphrase.trim().chars().count() >= 12
}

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
    let room_key = read_key(&paths.settings, "identity.key")
        .context("Ключ комнаты недоступен. Создайте комнату или войдите в существующую")?;
    let contacts_key =
        read_key(&paths.settings, "contacts.key").context("Ключ контактов недоступен")?;
    let payload = BackupPayload {
        format: "campfire-profile",
        version: FORMAT_VERSION,
        settings,
        room_key: &room_key,
        contacts_key: &contacts_key,
    };
    let encryptor = age::Encryptor::with_user_passphrase(passphrase);
    let mut encrypted = encryptor
        .wrap_output(Vec::new())
        .context("Не удалось начать шифрование")?;
    serde_json::to_writer(&mut encrypted, &payload).context("Не удалось зашифровать профиль")?;
    let ciphertext = encrypted
        .finish()
        .context("Не удалось завершить шифрование")?;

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

fn read_key(directory: &Path, filename: &str) -> Result<Zeroizing<[u8; 32]>> {
    let mut file = File::open(directory.join(filename))?;
    let mut key = Zeroizing::new([0; 32]);
    file.read_exact(&mut key[..])?;
    ensure!(file.read(&mut [0; 1])? == 0, "Неверный размер файла ключа");
    Ok(key)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encrypted_backup_recovers_profile_and_rejects_another_password() -> Result<()> {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("target")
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
