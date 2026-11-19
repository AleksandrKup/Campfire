use anyhow::{Context, Result, ensure};
use iroh::endpoint::Connection;
use sha2::{Digest, Sha256};
use std::{path::PathBuf, sync::Arc, time::Duration};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[cfg(test)]
use super::FIXTURE_SEND_DELAY_MILLISECONDS;
use super::{Attachment, Registry, safe_name, valid_id};
pub fn serve(connection: Connection, registry: Registry) {
    tokio::spawn(async move {
        let semaphore = Arc::new(tokio::sync::Semaphore::new(2));
        while let Ok((mut send_stream, mut receive_stream)) = connection.accept_bi().await {
            let Ok(permit) = semaphore.clone().try_acquire_owned() else {
                continue;
            };
            let registry = registry.clone();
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
                    let (attachment, path) = registry
                        .read()
                        .await
                        .get(&id)
                        .cloned()
                        .context("Файл недоступен")?;
                    let header = serde_json::to_vec(&attachment)?;
                    send_stream.write_u32(header.len() as u32).await?;
                    send_stream.write_all(&header).await?;
                    let mut file = tokio::fs::File::open(path).await?;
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
                        #[cfg(test)]
                        {
                            let delay = FIXTURE_SEND_DELAY_MILLISECONDS
                                .load(std::sync::atomic::Ordering::Relaxed);
                            if delay > 0 {
                                tokio::time::sleep(Duration::from_millis(delay)).await;
                            }
                        }
                        // Yield regularly so file streams cannot monopolize the network task.
                        tokio::task::yield_now().await;
                    }
                    send_stream.finish()?;
                    Ok::<(), anyhow::Error>(())
                }
                .await;
                if result.is_err() {
                    let _ = send_stream.reset(1u32.into());
                }
            });
        }
    });
}

pub async fn download(
    connection: Connection,
    expected: Attachment,
    root: PathBuf,
    progress: Arc<crate::networking::files::progress::TransferProgress>,
) -> Result<PathBuf> {
    let result = async {
        ensure!(valid_id(&expected.id), "Некорректный ID файла");
        let receive_stream = tokio::select! {
            biased;
            _ = progress.cancelled() => return Err(crate::networking::files::progress::cancellation_error()),
            result = async {
                let (mut send_stream, receive_stream) = connection.open_bi().await?;
                send_stream.write_u32(expected.id.len() as u32).await?;
                send_stream.write_all(expected.id.as_bytes()).await?;
                send_stream.finish()?;
                Ok::<_, anyhow::Error>(receive_stream)
            } => result?,
        };
        receive_download(receive_stream, &expected, root, &progress).await
    }
    .await;
    if let Err(error) = &result {
        progress.fail(error);
    }
    result
}

pub(super) async fn receive_download(
    receive_stream: impl tokio::io::AsyncRead + Unpin,
    expected: &Attachment,
    root: PathBuf,
    progress: &crate::networking::files::progress::TransferProgress,
) -> Result<PathBuf> {
    receive_download_with_open(
        receive_stream,
        expected,
        root,
        progress,
        |path| async move {
            tokio::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(path)
                .await
        },
    )
    .await
}

async fn read_with_cancellation<T>(
    progress: &crate::networking::files::progress::TransferProgress,
    timeout: Duration,
    read: impl std::future::Future<Output = std::io::Result<T>>,
) -> Result<T> {
    tokio::select! {
        biased;
        _ = progress.cancelled() => Err(crate::networking::files::progress::cancellation_error()),
        result = tokio::time::timeout(timeout, read) => Ok(result??),
    }
}

pub(super) async fn receive_download_with_open<OpenFile>(
    mut receive_stream: impl tokio::io::AsyncRead + Unpin,
    expected: &Attachment,
    root: PathBuf,
    progress: &crate::networking::files::progress::TransferProgress,
    open_file: impl FnOnce(PathBuf) -> OpenFile,
) -> Result<PathBuf>
where
    OpenFile: std::future::Future<Output = std::io::Result<tokio::fs::File>>,
{
    ensure!(valid_id(&expected.id), "Некорректный ID файла");
    let directory = root.join("Received").join(&expected.id);
    let final_path = directory.join(safe_name(&expected.name));
    let temporary = directory.join(format!("{}.part", crate::networking::room::random_id()));
    let receive = async {
        let length =
            read_with_cancellation(progress, Duration::from_secs(15), receive_stream.read_u32())
                .await? as usize;
        ensure!(length < 4096, "Некорректный заголовок файла");
        let mut header = vec![0; length];
        read_with_cancellation(
            progress,
            Duration::from_secs(15),
            receive_stream.read_exact(&mut header),
        )
        .await?;
        let actual: Attachment = serde_json::from_slice(&header)?;
        ensure!(
            &actual == expected,
            "Данные файла не совпали с предложением"
        );
        tokio::fs::create_dir_all(&directory).await?;
        progress.receiving();
        // Native filesystem operations must finish before cleanup. Cancelling
        // their futures cannot stop Tokio's already queued blocking work.
        let mut file = open_file(temporary.clone()).await?;
        let mut digest = Sha256::new();
        let mut remaining = expected.size;
        let mut buffer = vec![0; 64 * 1024];
        while remaining > 0 {
            let limit = remaining.min(buffer.len() as u64) as usize;
            let count = read_with_cancellation(
                progress,
                Duration::from_secs(30),
                receive_stream.read(&mut buffer[..limit]),
            )
            .await?;
            ensure!(count > 0, "Передача прервалась");
            file.write_all(&buffer[..count]).await?;
            file.flush().await?;
            digest.update(&buffer[..count]);
            remaining -= count as u64;
            progress.advance(count);
        }
        let mut extra = [0; 1];
        ensure!(
            read_with_cancellation(
                progress,
                Duration::from_secs(15),
                receive_stream.read(&mut extra)
            )
            .await?
                == 0,
            "Файл больше заявленного"
        );
        ensure!(
            format!("{:x}", digest.finalize()) == expected.sha256,
            "Контрольная сумма файла не совпала"
        );
        file.sync_all().await?;
        drop(file);
        Ok::<(), anyhow::Error>(())
    };
    let result = receive.await;
    let result = match result {
        Ok(()) if progress.begin_saving() => {
            // Finalization is deliberately uncancellable: an in-flight native
            // rename must not be reported as cancelled after committing a file.
            async {
                ensure!(!final_path.exists(), "Этот файл уже скачан");
                tokio::fs::rename(&temporary, &final_path).await?;
                Ok(())
            }
            .await
        }
        Ok(()) => Err(crate::networking::files::progress::cancellation_error()),
        Err(error) => Err(error),
    };
    if let Err(error) = result {
        if let Err(cleanup) = tokio::fs::remove_file(&temporary).await
            && cleanup.kind() != std::io::ErrorKind::NotFound
        {
            return Err(anyhow::Error::new(cleanup).context(format!(
                "Не удалось удалить временный файл после ошибки: {error}"
            )));
        }
        return Err(error);
    }
    progress.complete();
    Ok(final_path)
}
