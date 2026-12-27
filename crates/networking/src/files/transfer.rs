use anyhow::{Context, Result, ensure};
use campfire_application::chat::attachment_storage::{
    AttachmentIoError, DownloadCancelled, DownloadStorage, PendingDownload,
};
#[cfg(feature = "test-support")]
use campfire_infrastructure::attachments::{
    LocalAttachments, test_support::begin_download_with_open,
};
use iroh::endpoint::{Connection, SendStream};
use serde::{Deserialize, Serialize};
use std::{path::PathBuf, sync::Arc, time::Duration};
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};

use super::{
    Attachment, Registry,
    progress::{TransferProgress, cancellation_error, upload_cancellation_error},
    uploads::Uploads,
};

#[derive(Serialize, Deserialize)]
struct FileHeader {
    #[serde(flatten)]
    attachment: Attachment,
    resume_offset: u64,
}

#[cfg(feature = "test-support")]
pub(crate) mod request_tests {
    use super::*;

    pub(crate) fn cancelled_partial_open_keeps_the_cancelled_progress_state() {
        let progress = TransferProgress::new(1);
        progress.fail(&begin_download_error(Box::new(DownloadCancelled)));
        assert_eq!(
            progress.snapshot().phase,
            crate::files::progress::TransferPhase::Cancelled
        );
    }

    pub(crate) async fn only_exact_eight_byte_offsets_are_accepted() {
        assert_eq!(
            requested_offset(std::io::Cursor::new(0_u64.to_be_bytes()))
                .await
                .unwrap(),
            0
        );
        assert_eq!(
            requested_offset(std::io::Cursor::new(123_u64.to_be_bytes()))
                .await
                .unwrap(),
            123
        );
        for size in [0, 1, 7, 9, 100] {
            assert!(
                requested_offset(std::io::Cursor::new(vec![0; size]))
                    .await
                    .is_err()
            );
        }
    }
}

async fn requested_offset(reader: impl tokio::io::AsyncRead + Unpin) -> Result<u64> {
    let mut tail = Vec::new();
    tokio::time::timeout(
        Duration::from_secs(10),
        reader.take(9).read_to_end(&mut tail),
    )
    .await??;
    match tail.len() {
        8 => Ok(u64::from_be_bytes(
            tail.try_into().expect("Eight request bytes"),
        )),
        _ => anyhow::bail!("Некорректное смещение скачивания"),
    }
}

pub(crate) fn serve(connection: Connection, registry: Registry, uploads: Uploads) {
    tokio::spawn(async move {
        let peer_id = connection.remote_id().to_string();
        let semaphore = Arc::new(tokio::sync::Semaphore::new(2));
        while let Ok((mut send_stream, mut receive_stream)) = connection.accept_bi().await {
            let Ok(permit) = semaphore.clone().try_acquire_owned() else {
                continue;
            };
            let registry = registry.clone();
            let uploads = uploads.clone();
            let peer_id = peer_id.clone();
            tokio::spawn(async move {
                let _permit = permit;
                let result = async {
                    let size =
                        tokio::time::timeout(Duration::from_secs(10), receive_stream.read_u32())
                            .await?? as usize;
                    ensure!(size <= 128, "Слишком длинный ID файла");
                    let mut id = vec![0; size];
                    tokio::time::timeout(
                        Duration::from_secs(10),
                        receive_stream.read_exact(&mut id),
                    )
                    .await??;
                    let id = String::from_utf8(id)?;
                    let offset = requested_offset(&mut receive_stream).await?;
                    let (attachment, path) = registry
                        .read()
                        .await
                        .get(&id)
                        .cloned()
                        .context("Файл недоступен")?;
                    ensure!(offset <= attachment.size, "Смещение больше размера файла");
                    let progress = uploads.start(&peer_id, &attachment, offset)
                        .context("Файл больше не опубликован")?;
                    let result = tokio::select! {
                        biased;
                        _ = progress.cancelled() => Err(upload_cancellation_error()),
                        result = send_attachment(&mut send_stream, attachment, path, offset, &progress) => result,
                    };
                    match &result {
                        Ok(()) => progress.complete(),
                        Err(error) => progress.fail(error),
                    }
                    uploads.trim_finished();
                    result
                }
                .await;
                if result.is_err() {
                    let _ = send_stream.reset(1u32.into());
                }
            });
        }
    });
}

async fn send_attachment(
    send_stream: &mut SendStream,
    attachment: Attachment,
    path: PathBuf,
    offset: u64,
    progress: &TransferProgress,
) -> Result<()> {
    let mut file = tokio::fs::File::open(path).await?;
    let metadata = file.metadata().await?;
    ensure!(
        metadata.is_file() && metadata.len() == attachment.size,
        "Исходная копия файла изменилась"
    );
    file.seek(std::io::SeekFrom::Start(offset)).await?;
    let mut file = file.take(attachment.size - offset);
    let header = serde_json::to_vec(&FileHeader {
        attachment,
        resume_offset: offset,
    })?;
    tokio::time::timeout(Duration::from_secs(30), async {
        send_stream.write_u32(header.len() as u32).await?;
        send_stream.write_all(&header).await?;
        Ok::<(), anyhow::Error>(())
    })
    .await??;
    progress.sending();
    let mut buffer = vec![0; 32 * 1024];
    loop {
        let count = file.read(&mut buffer).await?;
        if count == 0 {
            break;
        }
        tokio::time::timeout(
            Duration::from_secs(30),
            send_stream.write_all(&buffer[..count]),
        )
        .await??;
        progress.advance(count);
        #[cfg(feature = "test-support")]
        {
            let delay =
                super::FIXTURE_SEND_DELAY_MILLISECONDS.load(std::sync::atomic::Ordering::Relaxed);
            if delay > 0 {
                tokio::time::sleep(Duration::from_millis(delay)).await;
            }
        }
        tokio::task::yield_now().await;
    }
    ensure!(file.limit() == 0, "Исходная копия файла изменилась");
    if !progress.begin_confirming() {
        return Err(upload_cancellation_error());
    }
    send_stream.finish()?;
    let stopped = tokio::time::timeout(Duration::from_secs(30), send_stream.stopped()).await??;
    ensure!(stopped.is_none(), "Получатель остановил передачу");
    Ok(())
}

pub async fn download(
    connection: Connection,
    expected: Attachment,
    store: &impl DownloadStorage,
    progress: Arc<TransferProgress>,
) -> Result<PathBuf> {
    let result = async {
        let partial = store
            .begin_download(&expected, &|| progress.stop_request())
            .await
            .map_err(begin_download_error)?;
        let offset = partial.offset();
        let opening = tokio::select! {
            biased;
            _ = progress.cancelled() => Err(cancellation_error()),
            result = async {
                let (mut request, response) = connection.open_bi().await?;
                request.write_u32(expected.id.len() as u32).await?;
                request.write_all(expected.id.as_bytes()).await?;
                request.write_u64(offset).await?;
                request.finish()?;
                Ok::<_, anyhow::Error>(response)
            } => result,
        };
        match opening {
            Ok(response) => receive_partial(response, &expected, partial, &progress).await,
            Err(error) => {
                partial
                    .close(progress.discard_partial())
                    .await
                    .map_err(anyhow::Error::from_boxed)?;
                Err(error)
            }
        }
    }
    .await;
    if let Err(error) = &result {
        progress.fail(error);
    }
    result
}

impl super::DownloadRequest {
    /// Shutdown or an offline peer can prevent the normal worker from starting.
    /// Let the store discard an explicitly cancelled prefix under its usual lock.
    pub(crate) async fn discard_cancelled(&self, store: &impl DownloadStorage) -> bool {
        if !self.progress.discard_partial() {
            return false;
        }
        let error = match store
            .begin_download(&self.attachment, &|| self.progress.stop_request())
            .await
        {
            Err(error) => begin_download_error(error),
            Ok(partial) => match partial.close(true).await {
                Ok(()) => cancellation_error(),
                Err(error) => anyhow::Error::from_boxed(error),
            },
        };
        self.progress.fail(&error);
        true
    }
}

fn begin_download_error(error: AttachmentIoError) -> anyhow::Error {
    if error.is::<DownloadCancelled>() {
        cancellation_error()
    } else {
        anyhow::Error::from_boxed(error)
    }
}

#[cfg(feature = "test-support")]
pub(super) async fn receive_download(
    reader: impl tokio::io::AsyncRead + Unpin,
    expected: &Attachment,
    root: PathBuf,
    progress: &TransferProgress,
) -> Result<PathBuf> {
    let partial = LocalAttachments::new(root)
        .begin_download(expected, &|| progress.stop_request())
        .await
        .map_err(begin_download_error)?;
    receive_partial(reader, expected, partial, progress).await
}

#[cfg(feature = "test-support")]
pub(super) async fn receive_download_with_open<OpenFile>(
    reader: impl tokio::io::AsyncRead + Unpin,
    expected: &Attachment,
    root: PathBuf,
    progress: &TransferProgress,
    open_file: impl FnOnce(PathBuf) -> OpenFile + Send,
) -> Result<PathBuf>
where
    OpenFile: std::future::Future<Output = std::io::Result<tokio::fs::File>> + Send,
{
    let partial = begin_download_with_open(
        &LocalAttachments::new(root),
        expected,
        &|| progress.stop_request(),
        open_file,
    )
    .await
    .map_err(begin_download_error)?;
    receive_partial(reader, expected, partial, progress).await
}

async fn read_with_cancellation<T>(
    progress: &TransferProgress,
    read: impl std::future::Future<Output = std::io::Result<T>>,
) -> Result<T> {
    tokio::select! {
        biased;
        _ = progress.cancelled() => Err(cancellation_error()),
        result = tokio::time::timeout(Duration::from_secs(30), read) => Ok(result??),
    }
}

#[derive(Debug)]
struct InvalidPayload(&'static str);
impl std::fmt::Display for InvalidPayload {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.0)
    }
}
impl std::error::Error for InvalidPayload {}

async fn receive_partial(
    mut response: impl tokio::io::AsyncRead + Unpin,
    expected: &Attachment,
    mut partial: impl PendingDownload,
    progress: &TransferProgress,
) -> Result<PathBuf> {
    let received = async {
        let length = read_with_cancellation(progress, response.read_u32()).await? as usize;
        ensure!(length < 4096, "Некорректный заголовок файла");
        let mut header = vec![0; length];
        read_with_cancellation(progress, response.read_exact(&mut header)).await?;
        let header: FileHeader = serde_json::from_slice(&header)?;
        ensure!(&header.attachment == expected, "Данные файла не совпали с предложением");
        let offset = partial.offset();
        ensure!(header.resume_offset == offset, "Отправитель подтвердил неверное смещение");
        let mut remaining = expected
            .size
            .checked_sub(offset)
            .context("Смещение больше размера файла")?;
        progress.resume_from(offset);
        progress.receiving();
        let mut buffer = vec![0; 64 * 1024];
        while remaining > 0 {
            let limit = remaining.min(buffer.len() as u64) as usize;
            let count = read_with_cancellation(progress, response.read(&mut buffer[..limit])).await?;
            ensure!(count > 0, "Передача прервалась. Частичная копия сохранена для докачки");
            // File operations are awaited without selecting cancellation: their
            // native work must finish before closing or removing the partial.
            partial
                .append(&buffer[..count])
                .await
                .map_err(anyhow::Error::from_boxed)?;
            remaining -= count as u64;
            progress.advance(count);
        }
        let mut extra = [0; 1];
        if read_with_cancellation(progress, response.read(&mut extra)).await? != 0 {
            return Err(InvalidPayload("Файл больше заявленного").into());
        }
        if !partial.matches_checksum(&expected.sha256) {
            return Err(InvalidPayload("Контрольная сумма файла не совпала. Частичная копия удалена; повтор начнёт скачивание заново").into());
        }
        Ok::<(), anyhow::Error>(())
    }.await;
    if let Err(error) = received {
        partial
            .close(progress.discard_partial() || error.is::<InvalidPayload>())
            .await
            .map_err(anyhow::Error::from_boxed)?;
        return Err(error);
    }
    if !progress.begin_saving() {
        partial
            .close(progress.discard_partial())
            .await
            .map_err(anyhow::Error::from_boxed)?;
        return Err(cancellation_error());
    }
    let path = partial.publish().await.map_err(anyhow::Error::from_boxed)?;
    progress.complete();
    Ok(path)
}
