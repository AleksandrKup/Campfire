//! File-backed receive transactions and resumable attachment prefixes.

use super::{LocalAttachments, native_filename, safe_name};
use crate::{
    platform_files::{is_redirected, publish_new_file},
    storage_usage::DOWNLOAD_LOCK_FILE,
};
use anyhow::{Context, Result, ensure};
use campfire_application::chat::attachment_storage::{
    AttachmentIoError, DownloadCancelled, DownloadStop, DownloadStorage, PendingDownload,
};
use campfire_domain::chat::{attachments::Attachment, valid_id};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
};
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};

pub struct PartialDownload {
    file: tokio::fs::File,
    path: PathBuf,
    destination: PathBuf,
    offset: u64,
    digest: Sha256,
    transfer_lock: fs::File,
}

pub fn partial_path(root: &Path, expected: &Attachment) -> Result<PathBuf> {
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
    match tokio::fs::symlink_metadata(path).await {
        Ok(metadata) => ensure!(
            !is_redirected(&metadata)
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

impl DownloadStorage for LocalAttachments {
    type Pending = PartialDownload;

    async fn begin_download(
        &self,
        expected: &Attachment,
        stop: &(impl Fn() -> Option<DownloadStop> + Sync),
    ) -> Result<Self::Pending, AttachmentIoError> {
        PartialDownload::open_with(&self.root, expected, stop, |path| async move {
            tokio::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .open(path)
                .await
        })
        .await
        .map_err(begin_error)
    }
}

fn begin_error(error: anyhow::Error) -> AttachmentIoError {
    match error.downcast::<DownloadCancelled>() {
        Ok(cancelled) => Box::new(cancelled),
        Err(error) => error.into_boxed_dyn_error(),
    }
}

#[cfg(feature = "test-support")]
pub async fn begin_download_with_open<OpenFile>(
    store: &LocalAttachments,
    expected: &Attachment,
    stop: &(impl Fn() -> Option<DownloadStop> + Sync),
    open_file: impl FnOnce(PathBuf) -> OpenFile + Send,
) -> Result<PartialDownload, AttachmentIoError>
where
    OpenFile: std::future::Future<Output = std::io::Result<tokio::fs::File>> + Send,
{
    PartialDownload::open_with(&store.root, expected, stop, open_file)
        .await
        .map_err(begin_error)
}

impl PartialDownload {
    async fn open_with<OpenFile>(
        root: &Path,
        expected: &Attachment,
        stop: &(impl Fn() -> Option<DownloadStop> + Sync),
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
        let lock_path = directory.join(DOWNLOAD_LOCK_FILE);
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
        let destination = directory.join(native_filename(safe_name(&expected.name)));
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
        let prepared = partial.hash_prefix(expected.size, stop).await;
        if let Err(error) = prepared {
            partial
                .finish_partial(stop() == Some(DownloadStop::Cancel))
                .await?;
            return Err(error);
        }
        Ok(partial)
    }

    async fn hash_prefix(
        &mut self,
        expected_size: u64,
        stop: &(impl Fn() -> Option<DownloadStop> + Sync),
    ) -> Result<()> {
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
            ensure!(stop().is_none(), DownloadCancelled);
            let limit = remaining.min(buffer.len() as u64) as usize;
            let count = self.file.read(&mut buffer[..limit]).await?;
            ensure!(count > 0, "Частичная копия изменилась во время чтения");
            self.digest.update(&buffer[..count]);
            remaining -= count as u64;
        }
        ensure!(stop().is_none(), DownloadCancelled);
        Ok(())
    }

    async fn finish_partial(self, discard: bool) -> Result<()> {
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

    async fn publish_partial(self) -> Result<PathBuf> {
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
            // Keep the lock even if the task waiting for the native rename is dropped.
            let _transfer_lock = transfer_lock;
            ensure!(
                path.parent() == destination.parent(),
                "Файлы публикации должны находиться в одной папке"
            );
            let directory = fs::canonicalize(path.parent().context("Нет папки частичной копии")?)?;
            let path = directory.join(path.file_name().context("Нет имени частичной копии")?);
            let destination =
                directory.join(destination.file_name().context("Нет имени готовой копии")?);
            publish_new_file(&path, &destination)?;
            Ok(())
        })
        .await??;
        Ok(published)
    }
}

impl PendingDownload for PartialDownload {
    fn offset(&self) -> u64 {
        self.offset
    }

    async fn append(&mut self, bytes: &[u8]) -> Result<(), AttachmentIoError> {
        self.file.write_all(bytes).await?;
        self.file.flush().await?;
        self.digest.update(bytes);
        Ok(())
    }

    fn matches_checksum(&self, sha256: &str) -> bool {
        let actual = format!("{:x}", self.digest.clone().finalize());
        actual.eq_ignore_ascii_case(sha256)
    }

    async fn close(self, discard: bool) -> Result<(), AttachmentIoError> {
        self.finish_partial(discard)
            .await
            .map_err(anyhow::Error::into_boxed_dyn_error)
    }

    async fn publish(self) -> Result<PathBuf, AttachmentIoError> {
        self.publish_partial()
            .await
            .map_err(anyhow::Error::into_boxed_dyn_error)
    }
}
