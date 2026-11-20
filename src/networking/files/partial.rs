use super::progress::{TransferProgress, cancellation_error};
use super::{Attachment, safe_name, valid_id};
use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
};
use tokio::io::{AsyncReadExt, AsyncSeekExt};

pub(super) struct PartialDownload {
    pub file: tokio::fs::File,
    pub path: PathBuf,
    pub destination: PathBuf,
    pub offset: u64,
    pub digest: Sha256,
    transfer_lock: fs::File,
}

pub(super) fn partial_path(root: &Path, expected: &Attachment) -> Result<PathBuf> {
    ensure!(valid_id(&expected.id), "Некорректный ID файла");
    ensure!(
        expected.sha256.len() == 64 && expected.sha256.bytes().all(|byte| byte.is_ascii_hexdigit()),
        "Некорректная контрольная сумма файла"
    );
    let identity = serde_json::to_vec(expected)?;
    Ok(root
        .join("Received")
        .join(&expected.id)
        .join(format!(".download-v1-{:x}.part", Sha256::digest(identity))))
}

async fn ordinary_path(path: &Path, directory: bool) -> Result<()> {
    use std::os::windows::fs::MetadataExt;
    match tokio::fs::symlink_metadata(path).await {
        Ok(metadata) => ensure!(
            metadata.file_attributes()
                & windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT.0
                == 0
                && if directory {
                    metadata.is_dir()
                } else {
                    metadata.is_file()
                },
            "Путь передачи не является обычным файлом или папкой"
        ),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    Ok(())
}

impl PartialDownload {
    pub async fn open(
        root: &Path,
        expected: &Attachment,
        progress: &TransferProgress,
    ) -> Result<Self> {
        Self::open_with(root, expected, progress, |path| async move {
            tokio::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .open(path)
                .await
        })
        .await
    }

    pub async fn open_with<OpenFile>(
        root: &Path,
        expected: &Attachment,
        progress: &TransferProgress,
        open_file: impl FnOnce(PathBuf) -> OpenFile,
    ) -> Result<Self>
    where
        OpenFile: std::future::Future<Output = std::io::Result<tokio::fs::File>>,
    {
        let path = partial_path(root, expected)?;
        let received = root.join("Received");
        let directory = received.join(&expected.id);
        ordinary_path(&received, true).await?;
        tokio::fs::create_dir_all(&received).await?;
        ordinary_path(&directory, true).await?;
        tokio::fs::create_dir_all(&directory).await?;
        let lock_path = directory.join(super::DOWNLOAD_LOCK_FILE);
        ordinary_path(&lock_path, false).await?;
        let lock = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(lock_path)?;
        lock.try_lock()
            .map_err(|_| anyhow::anyhow!("Этот файл уже скачивается другим заданием"))?;
        ordinary_path(&path, false).await?;
        let destination = directory.join(safe_name(&expected.name));
        // Keep completed copies untouched, including a corrupt local copy.
        ensure!(
            !destination.try_exists()?,
            "Этот файл уже скачан. Проверь его целостность"
        );
        // Await native operations even if cancellation arrives while they run.
        let file = open_file(path.clone()).await?;
        let mut partial = Self {
            file,
            path,
            destination,
            offset: 0,
            digest: Sha256::new(),
            transfer_lock: lock,
        };
        let prepared = partial.hash_prefix(expected.size, progress).await;
        if let Err(error) = prepared {
            partial.close(progress.cancellation_requested()).await?;
            return Err(error);
        }
        Ok(partial)
    }

    async fn hash_prefix(&mut self, expected_size: u64, progress: &TransferProgress) -> Result<()> {
        let metadata = self.file.metadata().await?;
        ensure!(
            metadata.is_file(),
            "Частичная копия не является обычным файлом"
        );
        if metadata.len() > expected_size {
            self.file.set_len(0).await?;
        }
        self.offset = self.file.metadata().await?.len();
        self.file.seek(std::io::SeekFrom::Start(0)).await?;
        let mut remaining = self.offset;
        let mut buffer = vec![0; 64 * 1024];
        while remaining > 0 {
            if progress.cancellation_requested() {
                return Err(cancellation_error());
            }
            let limit = remaining.min(buffer.len() as u64) as usize;
            let count = self.file.read(&mut buffer[..limit]).await?;
            ensure!(count > 0, "Частичная копия изменилась во время чтения");
            self.digest.update(&buffer[..count]);
            remaining -= count as u64;
        }
        if progress.cancellation_requested() {
            return Err(cancellation_error());
        }
        Ok(())
    }

    pub async fn close(self, discard: bool) -> Result<()> {
        let Self {
            file,
            path,
            transfer_lock,
            ..
        } = self;
        if !discard {
            file.sync_all().await?;
        }
        drop(file);
        if discard {
            match tokio::fs::remove_file(path).await {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(error).context("Не удалось удалить частичную копию"),
            }
        }
        drop(transfer_lock);
        Ok(())
    }

    pub async fn publish(self) -> Result<PathBuf> {
        use std::os::windows::ffi::OsStrExt;
        use windows::{
            Win32::Storage::FileSystem::{MOVEFILE_WRITE_THROUGH, MoveFileExW},
            core::PCWSTR,
        };
        self.file.sync_all().await?;
        let Self {
            file,
            path,
            destination,
            transfer_lock,
            ..
        } = self;
        drop(file);
        let published = destination.clone();
        tokio::task::spawn_blocking(move || -> Result<()> {
            ensure!(
                path.parent() == destination.parent(),
                "Файлы публикации должны находиться в одной папке"
            );
            let directory = fs::canonicalize(path.parent().context("Нет папки частичной копии")?)?;
            let path = directory.join(path.file_name().context("Нет имени частичной копии")?);
            let destination =
                directory.join(destination.file_name().context("Нет имени готовой копии")?);
            let source: Vec<_> = path.as_os_str().encode_wide().chain(Some(0)).collect();
            let target: Vec<_> = destination
                .as_os_str()
                .encode_wide()
                .chain(Some(0))
                .collect();
            // Same directory, no REPLACE_EXISTING: a concurrent final file wins.
            unsafe {
                MoveFileExW(
                    PCWSTR(source.as_ptr()),
                    PCWSTR(target.as_ptr()),
                    MOVEFILE_WRITE_THROUGH,
                )
            }?;
            Ok(())
        })
        .await??;
        drop(transfer_lock);
        Ok(published)
    }
}
