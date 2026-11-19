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
        Self::in_directory(directory)
    }

    fn in_directory(directory: &std::path::Path) -> io::Result<Self> {
        let root = directory.join("DataCampfire");
        let paths = Self {
            chats: root.join("Chats"),
            files: root.join("Files"),
            settings: root.join("Settings"),
            root,
        };
        for path in [&paths.chats, &paths.files, &paths.settings] {
            fs::create_dir_all(path).map_err(|error| {
                io::Error::new(error.kind(), format!("{}: {error}", path.display()))
            })?;
        }
        Ok(paths)
    }
}

pub fn save_json(path: &std::path::Path, value: &impl serde::Serialize) -> anyhow::Result<()> {
    use std::io::Write;
    let temporary = path.with_extension(format!("{}.tmp", crate::network::random_id()));
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temporary)?;
    let result = (|| -> anyhow::Result<()> {
        serde_json::to_writer_pretty(&mut file, value)?;
        file.flush()?;
        file.sync_all()?;
        Ok(())
    })();
    drop(file);
    if let Err(error) = result {
        let _ = fs::remove_file(&temporary);
        return Err(error);
    }
    if let Err(error) = fs::rename(&temporary, path) {
        let _ = fs::remove_file(&temporary);
        return Err(error.into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn one_instance_per_directory_allows_separate_portable_profiles() {
        let directory = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join(format!("instance-test-{}", crate::network::random_id()));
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
        let directory = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join(format!(
                "settings-failure-test-{}",
                crate::network::random_id()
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
        let directory = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join(format!("storage-test-{}", crate::network::random_id()));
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
