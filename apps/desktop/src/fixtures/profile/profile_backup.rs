#[cfg(test)]
mod tests {
    use crate::{profile_backup::export, storage::DataPaths};
    use anyhow::Result;
    use backup::{MAX_PROFILE_CIPHERTEXT_BYTES, MAX_PROFILE_PLAINTEXT_BYTES};
    use campfire_infrastructure::profile_backup::{self as backup, ExportProfile};
    use std::fs;
    use zeroize::Zeroizing;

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
        let payload = ExportProfile::<(), ()>::new(
            serde_json::from_str(settings)?,
            &[31; 32],
            &[33; 32],
            &[],
            &[],
        );
        let unpadded_size = serde_json::to_vec(&payload)?.len();
        let padding = "x".repeat(MAX_PROFILE_PLAINTEXT_BYTES as usize - unpadded_size);
        let mut large_settings = format!(r#"{{"name":"Boundary","padding":"{padding}"}}"#);
        let password = || Zeroizing::new("synthetic-size-limit-password".to_owned());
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
        let passphrase = || Zeroizing::new("synthetic-test-passphrase".to_owned());
        let path = export(&paths, r#"{"name":"fixture-profile"}"#, passphrase())?;
        let ciphertext = fs::read(&path)?;
        assert!(path.starts_with(paths.root.join("Backups")));
        assert_eq!(fs::read_dir(paths.root.join("Backups"))?.count(), 1);
        assert!(
            !ciphertext
                .windows(15)
                .any(|part| part == b"fixture-profile")
        );
        let plaintext = backup::read_authenticated(&path, passphrase())?;
        let payload: serde_json::Value = serde_json::from_str(&plaintext)?;
        assert_eq!(payload["format"], "campfire-profile");
        assert_eq!(payload["version"], 3);
        assert_eq!(payload["settings"]["name"], "fixture-profile");
        assert_eq!(payload["room_key"], serde_json::to_value([41; 32])?);
        assert_eq!(payload["contacts_key"], serde_json::to_value([43; 32])?);
        let wrong = Zeroizing::new("another-test-passphrase".to_owned());
        assert!(backup::read_authenticated(&path, wrong).is_err());
        fs::remove_dir_all(&paths.root)?;
        Ok(())
    }
}
