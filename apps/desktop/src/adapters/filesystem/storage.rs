#[cfg(test)]
use std::fs;
#[cfg(any(test, feature = "ui-fixture"))]
use std::path::PathBuf;
use std::{env, io};

pub(crate) use campfire_infrastructure::storage::{DataPaths, LoadedJson, write_atomically};

#[cfg(test)]
pub(crate) use campfire_infrastructure::storage::{load_json_recover, save_json};

pub(crate) fn initialize() -> io::Result<DataPaths> {
    #[cfg(test)]
    campfire_networking::test_support::install(initialize, crate::validate_ui_fixture_directory);
    let executable = env::current_exe()?;
    let directory = executable
        .parent()
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "Не найдена папка приложения"))?;
    #[cfg(any(test, feature = "ui-fixture"))]
    let directory =
        test_profile_directory(directory, env::var_os("CAMPFIRE_TEST_PROFILE").as_deref())?;
    #[cfg(any(test, feature = "ui-fixture"))]
    let directory = directory.as_path();
    DataPaths::in_directory(directory)
}

#[cfg(test)]
pub(crate) fn test_fixture_root() -> PathBuf {
    let root = initialize()
        .expect("locate test profile")
        .settings
        .join("Diagnostics/Fixtures");
    fs::create_dir_all(&root).expect("create test fixture directory");
    root
}

#[cfg(any(test, feature = "ui-fixture"))]
fn test_profile_directory(
    directory: &std::path::Path,
    profile: Option<&std::ffi::OsStr>,
) -> io::Result<PathBuf> {
    let Some(profile) = profile else {
        return Ok(directory.to_path_buf());
    };
    let profile = profile
        .to_str()
        .filter(|profile| {
            !profile.is_empty()
                && profile.len() <= 32
                && profile
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
        })
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "Некорректное имя тестового профиля",
            )
        })?;
    Ok(directory.join("DataCampfire/Profiles").join(profile))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn test_profiles_stay_inside_the_test_executables_data_folder() {
        let directory = std::path::Path::new(r"C:\synthetic-test-slot");
        assert_eq!(test_profile_directory(directory, None).unwrap(), directory);
        let selected =
            test_profile_directory(directory, Some(std::ffi::OsStr::new("appearance-1"))).unwrap();
        assert_eq!(
            selected,
            directory.join("DataCampfire/Profiles/appearance-1")
        );
        for invalid in ["", "../outside", "a/b", "a\\b", "C:outside", "a b", "🔥"] {
            assert!(
                test_profile_directory(directory, Some(std::ffi::OsStr::new(invalid))).is_err()
            );
        }
    }
    #[derive(Default, serde::Serialize, serde::Deserialize)]
    struct TestSettings {
        name: String,
    }
    #[test]
    fn missing_primary_recovers_latest_backup() {
        let root = crate::storage::test_fixture_root().join(format!(
            "missing-primary-{}",
            crate::identifiers::random_id()
        ));
        fs::create_dir_all(&root).unwrap();
        let path = root.join("settings.json");
        save_json(
            &path,
            &TestSettings {
                name: "retained".into(),
            },
        )
        .unwrap();
        fs::remove_file(&path).unwrap();
        let loaded = load_json_recover::<TestSettings>(&path, |_| Ok(())).unwrap();
        assert_eq!(loaded.value.name, "retained");
        assert!(loaded.notice.is_some());
        assert!(path.is_file());
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn corrupt_profile_without_backup_is_archived_before_defaults() {
        let root = crate::storage::test_fixture_root()
            .join(format!("no-backup-{}", crate::identifiers::random_id()));
        fs::create_dir_all(&root).unwrap();
        let path = root.join("settings.json");
        fs::write(&path, b"broken").unwrap();
        let loaded = load_json_recover::<TestSettings>(&path, |_| Ok(())).unwrap();
        assert!(loaded.value.name.is_empty());
        assert!(loaded.notice.is_some());
        let archive = fs::read_dir(root.join("Recovery"))
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        assert_eq!(fs::read(archive).unwrap(), b"broken");
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn corrupt_settings_restore_backup_and_preserve_original_bytes() {
        let root = crate::storage::test_fixture_root()
            .join(format!("recovery-test-{}", crate::identifiers::random_id()));
        fs::create_dir_all(&root).unwrap();
        let path = root.join("settings.json");
        save_json(
            &path,
            &TestSettings {
                name: "previous".into(),
            },
        )
        .unwrap();
        save_json(
            &path,
            &TestSettings {
                name: "latest".into(),
            },
        )
        .unwrap();
        fs::write(&path, b"{broken settings").unwrap();
        let loaded = load_json_recover::<TestSettings>(&path, |_| Ok(())).unwrap();
        assert_eq!(loaded.value.name, "latest");
        assert!(loaded.notice.is_some());
        let archive = fs::read_dir(root.join("Recovery"))
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        assert_eq!(fs::read(archive).unwrap(), b"{broken settings");
        assert_eq!(
            load_json_recover::<TestSettings>(&path, |_| Ok(()))
                .unwrap()
                .value
                .name,
            "latest"
        );
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn failed_archive_does_not_reset_profile() {
        let root = crate::storage::test_fixture_root().join(format!(
            "archive-failure-test-{}",
            crate::identifiers::random_id()
        ));
        fs::create_dir_all(&root).unwrap();
        let path = root.join("settings.json");
        fs::write(&path, b"{keep this corrupt profile").unwrap();
        fs::write(root.join("Recovery"), b"directory is blocked").unwrap();
        assert!(load_json_recover::<TestSettings>(&path, |_| Ok(())).is_err());
        assert_eq!(fs::read(path).unwrap(), b"{keep this corrupt profile");
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn one_instance_per_directory_allows_separate_portable_profiles() {
        let directory = crate::storage::test_fixture_root()
            .join(format!("instance-test-{}", crate::identifiers::random_id()));
        let first_profile = DataPaths::in_directory(&directory.join("first")).unwrap();
        let second_profile = DataPaths::in_directory(&directory.join("second")).unwrap();
        let first_lock = first_profile.lock_instance().unwrap();
        assert!(first_profile.lock_instance().is_err());
        let second_lock = second_profile.lock_instance().unwrap();
        drop(first_lock);
        let reopened = first_profile.lock_instance().unwrap();
        drop((reopened, second_lock));
        fs::remove_dir_all(directory).unwrap();
    }
    #[test]
    fn failed_settings_replace_removes_temporary_file() {
        let directory = crate::storage::test_fixture_root().join(format!(
            "settings-failure-test-{}",
            crate::identifiers::random_id()
        ));
        let destination = directory.join("settings.json");
        fs::create_dir_all(&destination).unwrap();
        fs::write(destination.join("keep.txt"), b"preserved").unwrap();
        assert!(save_json(&destination, &serde_json::json!({"name": "test"})).is_err());
        assert_eq!(fs::read_dir(&directory).unwrap().count(), 1);
        assert_eq!(
            fs::read(destination.join("keep.txt")).unwrap(),
            b"preserved"
        );
        fs::remove_dir_all(directory).unwrap();
    }
    #[test]
    fn portable_data_creation_preserves_chats_and_settings() {
        let directory = crate::storage::test_fixture_root()
            .join(format!("storage-test-{}", crate::identifiers::random_id()));
        let paths = DataPaths::in_directory(&directory).unwrap();
        assert_eq!(paths.root, directory.join("DataCampfire"));
        fs::write(paths.chats.join("history.jsonl"), b"existing messages").unwrap();
        assert_eq!(
            fs::read(paths.chats.join("history.jsonl")).unwrap(),
            b"existing messages"
        );
        assert!(!directory.join("Data").exists());
        let settings = paths.settings.join("settings.json");
        save_json(&settings, &serde_json::json!({"name":"first"})).unwrap();
        save_json(&settings, &serde_json::json!({"name":"second"})).unwrap();
        assert!(fs::read_to_string(settings).unwrap().contains("second"));
        DataPaths::in_directory(&directory).unwrap();
        assert_eq!(
            fs::read(paths.chats.join("history.jsonl")).unwrap(),
            b"existing messages"
        );
    }
}
