use std::{env, fs, io, path::PathBuf};

#[derive(Clone)]
pub struct DataPaths {
    pub root: PathBuf,
    pub chats: PathBuf,
    pub files: PathBuf,
    pub settings: PathBuf,
}

impl DataPaths {
    pub fn lock_instance(&self) -> anyhow::Result<fs::File> {
        let lock = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(self.root.join("Settings/application.lock"))?;
        lock.try_lock().map_err(|error| {
            anyhow::anyhow!("Эта копия Campfire уже запущена или папка данных недоступна: {error}")
        })?;
        Ok(lock)
    }
    pub fn initialize() -> io::Result<Self> {
        let executable = env::current_exe()?;
        let directory = executable.parent().ok_or_else(|| {
            io::Error::new(io::ErrorKind::NotFound, "Не найдена папка приложения")
        })?;
        #[cfg(test)]
        let directory =
            test_profile_directory(directory, env::var_os("CAMPFIRE_TEST_PROFILE").as_deref())?;
        #[cfg(test)]
        let directory = directory.as_path();
        Self::in_directory(directory)
    }

    pub(crate) fn in_directory(directory: &std::path::Path) -> io::Result<Self> {
        let root = directory.join("DataCampfire");
        let paths = Self {
            chats: root.join("Chats"),
            files: root.join("Files"),
            settings: root.join("Settings"),
            root,
        };
        #[cfg(target_os = "linux")]
        {
            create_private_directory(&paths.root)?;
            create_private_directory(&paths.settings)?;
        }
        for path in [&paths.chats, &paths.files, &paths.settings] {
            fs::create_dir_all(path).map_err(|error| {
                io::Error::new(error.kind(), format!("{}: {error}", path.display()))
            })?;
        }
        Ok(paths)
    }
}

#[cfg(target_os = "linux")]
fn create_private_directory(path: &std::path::Path) -> io::Result<()> {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};

    match fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)
    {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(error),
    }
    let metadata = fs::symlink_metadata(path)?;
    if !metadata.is_dir() || metadata.uid() != rustix::process::geteuid().as_raw() {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "Campfire требует собственную папку данных без символических ссылок",
        ));
    }
    if metadata.mode() & 0o077 != 0 {
        fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

#[cfg(test)]
pub(crate) fn test_fixture_root() -> PathBuf {
    let root = DataPaths::initialize()
        .expect("locate test profile")
        .settings
        .join("Diagnostics/Fixtures");
    fs::create_dir_all(&root).expect("create test fixture directory");
    root
}

#[cfg(test)]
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

pub fn save_json<T: serde::Serialize + serde::de::DeserializeOwned>(
    path: &std::path::Path,
    value: &T,
) -> anyhow::Result<()> {
    let bytes = serde_json::to_vec_pretty(value)?;
    // A serializer must not produce a profile that its own type cannot read.
    let _: T = serde_json::from_slice(&bytes)?;
    // Never overwrite a known-good backup with a corrupt or incompatible file.
    if path.is_file() {
        let previous = fs::read(path)?;
        if serde_json::from_slice::<T>(&previous).is_ok() {
            write_atomically(&path.with_extension("backup.json"), &previous)?;
        }
    }
    write_atomically(path, &bytes)?;
    write_atomically(&path.with_extension("backup.json"), &bytes)
}

pub(crate) fn write_atomically(path: &std::path::Path, bytes: &[u8]) -> anyhow::Result<()> {
    use std::io::Write;
    let temporary = path.with_extension(format!("{}.tmp", crate::networking::room::random_id()));
    let result = (|| -> anyhow::Result<()> {
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(target_os = "linux")]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&temporary)?;
        file.write_all(bytes)?;
        file.flush()?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temporary, path)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

pub struct LoadedJson<T> {
    pub value: T,
    pub notice: Option<String>,
}

pub fn load_json_recover<T>(
    path: &std::path::Path,
    validate: impl Fn(&T) -> anyhow::Result<()>,
) -> anyhow::Result<LoadedJson<T>>
where
    T: serde::Serialize + serde::de::DeserializeOwned + Default,
{
    let bytes = match fs::read(path) {
        Ok(bytes) => Some(bytes),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(error.into()),
    };
    if let Some(bytes) = &bytes {
        if let Ok(value) = serde_json::from_slice(bytes) {
            validate(&value)?;
            return Ok(LoadedJson {
                value,
                notice: None,
            });
        }
        archive_corrupt_file(path, bytes)?;
    }
    let backup_path = path.with_extension("backup.json");
    let mut corrupt_backup = false;
    let backup = match fs::read(&backup_path) {
        Ok(bytes) => match serde_json::from_slice::<T>(&bytes) {
            Ok(value) => {
                validate(&value)?;
                Some(value)
            }
            Err(_) => {
                archive_corrupt_file(&backup_path, &bytes)?;
                corrupt_backup = true;
                None
            }
        },
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(error.into()),
    };
    let (value, notice) = match backup {
        Some(value) => (value, "Настройки восстановлены из резервной копии."),
        None if bytes.is_none() && !corrupt_backup => {
            return Ok(LoadedJson {
                value: T::default(),
                notice: None,
            });
        }
        None => (
            T::default(),
            "Настройки повреждены. Исходный файл сохранён в Settings/Recovery; загружены начальные настройки.",
        ),
    };
    validate(&value)?;
    save_json(path, &value)?;
    Ok(LoadedJson {
        value,
        notice: Some(notice.into()),
    })
}

fn archive_corrupt_file(path: &std::path::Path, bytes: &[u8]) -> anyhow::Result<()> {
    use std::io::Write;
    let directory = path
        .parent()
        .ok_or_else(|| anyhow::anyhow!("Не найдена папка настроек"))?
        .join("Recovery");
    fs::create_dir_all(&directory)?;
    let filename = path
        .file_name()
        .ok_or_else(|| anyhow::anyhow!("Не найдено имя файла настроек"))?;
    let archive = directory.join(format!(
        "{}-{}.corrupt",
        filename.to_string_lossy(),
        crate::networking::room::random_id()
    ));
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(archive)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    Ok(())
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
            crate::networking::room::random_id()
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
        let root = crate::storage::test_fixture_root().join(format!(
            "no-backup-{}",
            crate::networking::room::random_id()
        ));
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
        let root = crate::storage::test_fixture_root().join(format!(
            "recovery-test-{}",
            crate::networking::room::random_id()
        ));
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
            crate::networking::room::random_id()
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
        let directory = crate::storage::test_fixture_root().join(format!(
            "instance-test-{}",
            crate::networking::room::random_id()
        ));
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
            crate::networking::room::random_id()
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
        let directory = crate::storage::test_fixture_root().join(format!(
            "storage-test-{}",
            crate::networking::room::random_id()
        ));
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
