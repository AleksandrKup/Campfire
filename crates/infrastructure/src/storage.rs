use std::{fs, io, path::PathBuf};

#[cfg(any(test, feature = "test-support", feature = "ui-fixture"))]
mod fixture;
#[cfg(any(test, feature = "test-support"))]
pub use fixture::test_fixture_root;
#[cfg(any(test, feature = "test-support", feature = "ui-fixture"))]
pub use fixture::{initialize_fixture, validate_ui_fixture_directory};

#[cfg(test)]
mod tests;

/// Open the portable profile alongside the running executable.
pub fn initialize() -> io::Result<DataPaths> {
    DataPaths::in_directory(&executable_directory()?)
}

fn executable_directory() -> io::Result<PathBuf> {
    let mut directory = std::env::current_exe()?;
    if !directory.pop() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "Не найдена папка приложения",
        ));
    }
    Ok(directory)
}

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
    pub fn in_directory(directory: &std::path::Path) -> io::Result<Self> {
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

pub fn save_json<T: serde::Serialize + serde::de::DeserializeOwned>(
    path: &std::path::Path,
    value: &T,
) -> anyhow::Result<()> {
    match save_json_with_outcome(path, value)? {
        JsonSaveOutcome::Saved => Ok(()),
        JsonSaveOutcome::BackupRefreshFailed(error) => Err(error),
    }
}

pub enum JsonSaveOutcome {
    Saved,
    /// The primary file was committed before refreshing the backup failed.
    BackupRefreshFailed(anyhow::Error),
}

/// Preserve the distinction between a failed write and a failed backup refresh.
pub fn save_json_with_outcome<T: serde::Serialize + serde::de::DeserializeOwned>(
    path: &std::path::Path,
    value: &T,
) -> anyhow::Result<JsonSaveOutcome> {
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
    Ok(
        match write_atomically(&path.with_extension("backup.json"), &bytes) {
            Ok(()) => JsonSaveOutcome::Saved,
            Err(error) => JsonSaveOutcome::BackupRefreshFailed(error),
        },
    )
}

pub fn write_atomically(path: &std::path::Path, bytes: &[u8]) -> anyhow::Result<()> {
    use std::io::Write;
    let temporary = path.with_extension(format!("{}.tmp", crate::identifiers::random_id()));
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
        crate::identifiers::random_id()
    ));
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(archive)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    Ok(())
}
