use anyhow::{Context, Result, ensure};
use iroh::endpoint::Connection;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{collections::HashMap, path::PathBuf, sync::Arc, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    sync::RwLock,
};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Attachment {
    pub id: String,
    pub name: String,
    pub size: u64,
    pub sha256: String,
}

pub type Registry = Arc<RwLock<HashMap<String, (Attachment, PathBuf)>>>;
#[cfg(test)]
pub(crate) static FIXTURE_SEND_DELAY_MILLISECONDS: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);

/// Locate a previously downloaded attachment without contacting its sender.
/// This restores the local open-file action; it does not revalidate the hash.
pub fn existing_download(root: &std::path::Path, attachment: &Attachment) -> Option<PathBuf> {
    if !valid_id(&attachment.id) {
        return None;
    }
    let path = root
        .join("Received")
        .join(&attachment.id)
        .join(safe_name(&attachment.name));
    let metadata = std::fs::metadata(&path).ok()?;
    (metadata.is_file() && metadata.len() == attachment.size).then_some(path)
}

pub async fn verify_download(root: &std::path::Path, attachment: &Attachment) -> Result<()> {
    ensure!(valid_id(&attachment.id), "Некорректный ID файла");
    ensure!(
        attachment.sha256.len() == 64
            && attachment
                .sha256
                .bytes()
                .all(|byte| byte.is_ascii_hexdigit()),
        "Некорректная контрольная сумма"
    );
    let path = root
        .join("Received")
        .join(&attachment.id)
        .join(safe_name(&attachment.name));
    let mut file = tokio::fs::File::open(&path)
        .await
        .context("Скачанный файл недоступен")?;
    let metadata = file.metadata().await?;
    ensure!(
        metadata.is_file() && metadata.len() == attachment.size,
        "Размер сохранённого файла изменился"
    );
    let mut digest = Sha256::new();
    let mut length = 0u64;
    let mut buffer = vec![0; 64 * 1024];
    loop {
        let count = file.read(&mut buffer).await?;
        if count == 0 {
            break;
        }
        length = length
            .checked_add(count as u64)
            .context("Размер файла переполнен")?;
        ensure!(
            length <= attachment.size,
            "Размер файла изменился во время проверки"
        );
        digest.update(&buffer[..count]);
        tokio::task::yield_now().await;
    }
    ensure!(
        length == attachment.size && file.metadata().await?.len() == attachment.size,
        "Размер файла изменился во время проверки"
    );
    ensure!(
        format!("{:x}", digest.finalize()).eq_ignore_ascii_case(&attachment.sha256),
        "Контрольная сумма не совпала: файл изменён или повреждён"
    );
    Ok(())
}

pub async fn prepare(path: PathBuf, root: PathBuf, registry: Registry) -> Result<Attachment> {
    let name = safe_name(
        path.file_name()
            .context("Не выбрано имя файла")?
            .to_string_lossy()
            .as_ref(),
    );
    let id = crate::network::random_id();
    let outgoing = root.join("Outgoing");
    tokio::fs::create_dir_all(&outgoing).await?;
    let directory = outgoing.join(&id);
    tokio::fs::create_dir(&directory).await?;
    let destination = directory.join(&name);
    let result = async {
        // Keep a private snapshot: the original can be changed or moved after sending.
        let mut source = tokio::fs::File::open(path).await?;
        let mut output = tokio::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&destination)
            .await?;
        let mut digest = Sha256::new();
        let mut size = 0;
        let mut buffer = vec![0; 64 * 1024];
        loop {
            let count = source.read(&mut buffer).await?;
            if count == 0 {
                break;
            }
            output.write_all(&buffer[..count]).await?;
            digest.update(&buffer[..count]);
            size += count as u64;
        }
        output.sync_all().await?;
        let attachment = Attachment {
            id: id.clone(),
            name,
            size,
            sha256: format!("{:x}", digest.finalize()),
        };
        tokio::fs::write(
            directory.join("metadata.json"),
            serde_json::to_vec(&attachment)?,
        )
        .await?;
        Ok::<_, anyhow::Error>(attachment)
    }
    .await;
    let attachment = match result {
        Ok(attachment) => attachment,
        Err(error) => {
            let _ = tokio::fs::remove_dir_all(&directory).await;
            return Err(error);
        }
    };
    registry
        .write()
        .await
        .insert(id, (attachment.clone(), destination));
    Ok(attachment)
}

pub async fn restore(root: &std::path::Path, registry: &Registry) -> Result<()> {
    let mut entries = match tokio::fs::read_dir(root.join("Outgoing")).await {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error.into()),
    };
    while let Some(entry) = entries.next_entry().await? {
        let Ok(bytes) = tokio::fs::read(entry.path().join("metadata.json")).await else {
            continue;
        };
        let Ok(attachment) = serde_json::from_slice::<Attachment>(&bytes) else {
            continue;
        };
        if !valid_id(&attachment.id) || entry.file_name().to_string_lossy() != attachment.id {
            continue;
        }
        let path = entry.path().join(safe_name(&attachment.name));
        if path.is_file() {
            registry
                .write()
                .await
                .insert(attachment.id.clone(), (attachment, path));
        }
    }
    Ok(())
}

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
    progress: Arc<crate::file_transfer::TransferProgress>,
) -> Result<PathBuf> {
    let result = async {
        ensure!(valid_id(&expected.id), "Некорректный ID файла");
        let receive_stream = tokio::select! {
            biased;
            _ = progress.cancelled() => return Err(crate::file_transfer::cancellation_error()),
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

async fn receive_download(
    receive_stream: impl tokio::io::AsyncRead + Unpin,
    expected: &Attachment,
    root: PathBuf,
    progress: &crate::file_transfer::TransferProgress,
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
    progress: &crate::file_transfer::TransferProgress,
    timeout: Duration,
    read: impl std::future::Future<Output = std::io::Result<T>>,
) -> Result<T> {
    tokio::select! {
        biased;
        _ = progress.cancelled() => Err(crate::file_transfer::cancellation_error()),
        result = tokio::time::timeout(timeout, read) => Ok(result??),
    }
}

async fn receive_download_with_open<OpenFile>(
    mut receive_stream: impl tokio::io::AsyncRead + Unpin,
    expected: &Attachment,
    root: PathBuf,
    progress: &crate::file_transfer::TransferProgress,
    open_file: impl FnOnce(PathBuf) -> OpenFile,
) -> Result<PathBuf>
where
    OpenFile: std::future::Future<Output = std::io::Result<tokio::fs::File>>,
{
    ensure!(valid_id(&expected.id), "Некорректный ID файла");
    let directory = root.join("Received").join(&expected.id);
    let final_path = directory.join(safe_name(&expected.name));
    let temporary = directory.join(format!("{}.part", crate::network::random_id()));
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
        Ok(()) => Err(crate::file_transfer::cancellation_error()),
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

pub fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
}

fn safe_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .take(150)
        .map(|character| {
            if character.is_control() || "<>:\"/\\|?*".contains(character) {
                '_'
            } else {
                character
            }
        })
        .collect();
    let cleaned = cleaned.trim_matches([' ', '.']);
    // A prefix also avoids Windows device names such as CON, NUL and COM1.
    if cleaned.starts_with("file_") {
        cleaned.to_owned()
    } else {
        format!(
            "file_{}",
            if cleaned.is_empty() {
                "attachment"
            } else {
                cleaned
            }
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn offline_integrity_check_detects_same_size_corruption_without_changing_files() {
        for payload in [b"".as_slice(), b"good".as_slice()] {
            let (root, mut attachment) = transfer_fixture(payload);
            let directory = root.join("Received").join(&attachment.id);
            tokio::fs::create_dir_all(&directory).await.unwrap();
            let path = directory.join(safe_name(&attachment.name));
            tokio::fs::write(&path, payload).await.unwrap();
            verify_download(&root, &attachment).await.unwrap();
            if !payload.is_empty() {
                tokio::fs::write(&path, b"evil").await.unwrap();
                assert!(existing_download(&root, &attachment).is_some());
                assert!(verify_download(&root, &attachment).await.is_err());
                assert_eq!(tokio::fs::read(&path).await.unwrap(), b"evil");
            }
            attachment.id = "../../outside".into();
            assert!(verify_download(&root, &attachment).await.is_err());
            std::fs::remove_dir_all(root).unwrap();
        }
    }
    fn transfer_fixture(payload: &[u8]) -> (PathBuf, Attachment) {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join(format!("transfer-test-{}", crate::network::random_id()));
        let attachment = Attachment {
            id: crate::network::random_id(),
            name: "fixture.bin".into(),
            size: payload.len() as u64,
            sha256: format!("{:x}", Sha256::digest(payload)),
        };
        (root, attachment)
    }
    async fn fixture_header(writer: &mut tokio::io::DuplexStream, attachment: &Attachment) {
        let header = serde_json::to_vec(attachment).unwrap();
        writer.write_u32(header.len() as u32).await.unwrap();
        writer.write_all(&header).await.unwrap();
    }
    #[tokio::test]
    async fn cancellation_waits_for_in_flight_file_creation_before_cleanup() {
        let (root, attachment) = transfer_fixture(b"payload");
        let header = serde_json::to_vec(&attachment).unwrap();
        let mut stream = (header.len() as u32).to_be_bytes().to_vec();
        stream.extend_from_slice(&header);
        let progress = Arc::new(crate::file_transfer::TransferProgress::new(attachment.size));
        let receiver_progress = progress.clone();
        let receiver_root = root.clone();
        let attachment_id = attachment.id.clone();
        let (started, opening) = tokio::sync::oneshot::channel();
        let (resume, resumed) = std::sync::mpsc::channel();
        let (finished, created) = tokio::sync::oneshot::channel();
        let mut receiver = tokio::spawn(async move {
            receive_download_with_open(
                std::io::Cursor::new(stream),
                &attachment,
                receiver_root,
                &receiver_progress,
                |path| async move {
                    // Model Tokio's non-cancellable native operation. The file
                    // is created only after cancellation has been requested.
                    tokio::task::spawn_blocking(move || {
                        let _ = started.send(());
                        resumed.recv_timeout(Duration::from_secs(5)).unwrap();
                        let result = std::fs::OpenOptions::new()
                            .write(true)
                            .create_new(true)
                            .open(path);
                        let _ = finished.send(());
                        result.map(tokio::fs::File::from_std)
                    })
                    .await
                    .unwrap()
                },
            )
            .await
        });
        tokio::time::timeout(Duration::from_secs(5), opening)
            .await
            .unwrap()
            .unwrap();
        progress.cancel();
        let early = tokio::time::timeout(Duration::from_millis(100), &mut receiver).await;
        let waited_for_creation = early.is_err();
        resume.send(()).unwrap();
        tokio::time::timeout(Duration::from_secs(5), created)
            .await
            .unwrap()
            .unwrap();
        let result = match early {
            Ok(result) => result.unwrap(),
            Err(_) => tokio::time::timeout(Duration::from_secs(5), receiver)
                .await
                .unwrap()
                .unwrap(),
        };
        assert!(result.is_err());
        let remaining = std::fs::read_dir(root.join("Received").join(attachment_id))
            .unwrap()
            .count();
        std::fs::remove_dir_all(root).unwrap();
        assert!(
            waited_for_creation,
            "Cancellation dropped an in-flight file creation"
        );
        assert_eq!(
            remaining, 0,
            "Cancellation left a late-created partial file"
        );
    }

    #[tokio::test]
    async fn cancellation_interrupts_a_stalled_partial_file_and_removes_it() {
        let (root, attachment) = transfer_fixture(&vec![7; 128 * 1024]);
        let (reader, mut writer) = tokio::io::duplex(1024);
        let offered = attachment.clone();
        let sender = tokio::spawn(async move {
            fixture_header(&mut writer, &offered).await;
            writer.write_all(&[7; 1024]).await.unwrap();
            std::future::pending::<()>().await;
        });
        let progress = crate::file_transfer::TransferProgress::new(attachment.size);
        let cancel = async {
            tokio::time::timeout(Duration::from_secs(3), async {
                while progress.snapshot().received == 0 {
                    tokio::task::yield_now().await;
                }
            })
            .await
            .unwrap();
            progress.cancel();
        };
        let (result, ()) = tokio::time::timeout(Duration::from_secs(5), async {
            tokio::join!(
                receive_download(reader, &attachment, root.clone(), &progress),
                cancel
            )
        })
        .await
        .unwrap();
        sender.abort();
        assert!(result.is_err());
        let directory = root.join("Received").join(&attachment.id);
        assert_eq!(std::fs::read_dir(&directory).unwrap().count(), 0);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[tokio::test]
    async fn verified_download_reports_actual_bytes_and_keeps_an_existing_copy() {
        let payload = vec![3; 128 * 1024];
        let (root, attachment) = transfer_fixture(&payload);
        let (reader, mut writer) = tokio::io::duplex(1024);
        let offered = attachment.clone();
        let sent = payload.clone();
        let sender = tokio::spawn(async move {
            fixture_header(&mut writer, &offered).await;
            writer.write_all(&sent).await.unwrap();
        });
        let progress = crate::file_transfer::TransferProgress::new(attachment.size);
        let path = receive_download(reader, &attachment, root.clone(), &progress)
            .await
            .unwrap();
        sender.await.unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), payload);
        assert_eq!(
            progress.snapshot().phase,
            crate::file_transfer::TransferPhase::Complete
        );
        assert_eq!(progress.snapshot().received, attachment.size);
        assert!(path.starts_with(&root));
        let (reader, mut writer) = tokio::io::duplex(1024);
        let offered = attachment.clone();
        let sender = tokio::spawn(async move {
            fixture_header(&mut writer, &offered).await;
            writer.write_all(&payload).await.unwrap();
        });
        let retry = crate::file_transfer::TransferProgress::new(attachment.size);
        assert!(
            receive_download(reader, &attachment, root.clone(), &retry)
                .await
                .is_err()
        );
        sender.await.unwrap();
        assert_eq!(
            std::fs::read_dir(path.parent().unwrap()).unwrap().count(),
            1
        );
        std::fs::remove_dir_all(root).unwrap();
    }
    #[tokio::test]
    async fn corrupt_payload_never_becomes_a_downloaded_file() {
        let (root, attachment) = transfer_fixture(b"good");
        let (reader, mut writer) = tokio::io::duplex(1024);
        let offered = attachment.clone();
        let sender = tokio::spawn(async move {
            fixture_header(&mut writer, &offered).await;
            writer.write_all(b"evil").await.unwrap();
        });
        let progress = crate::file_transfer::TransferProgress::new(attachment.size);
        assert!(
            receive_download(reader, &attachment, root.clone(), &progress)
                .await
                .is_err()
        );
        sender.await.unwrap();
        assert_eq!(
            std::fs::read_dir(root.join("Received").join(attachment.id))
                .unwrap()
                .count(),
            0
        );
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn downloaded_attachment_is_found_after_restart() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join(format!(
                "download-restore-test-{}",
                crate::network::random_id()
            ));
        let mut attachment = Attachment {
            id: "saved_attachment".into(),
            name: "notes.txt".into(),
            size: 5,
            sha256: String::new(),
        };
        let directory = root.join("Received").join(&attachment.id);
        std::fs::create_dir_all(&directory).unwrap();
        let path = directory.join(safe_name(&attachment.name));
        std::fs::write(&path, b"hello").unwrap();
        assert_eq!(existing_download(&root, &attachment), Some(path));
        attachment.size = 6;
        assert!(existing_download(&root, &attachment).is_none());
        attachment.id = "../../outside".into();
        assert!(existing_download(&root, &attachment).is_none());
        std::fs::remove_dir_all(root).unwrap();
    }
    #[tokio::test]
    async fn failed_snapshot_leaves_no_attachment_directory() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join(format!("files-test-{}", crate::network::random_id()));
        let registry = Registry::default();

        let result = prepare(root.join("missing.txt"), root.clone(), registry.clone()).await;
        let entries = std::fs::read_dir(root.join("Outgoing")).unwrap().count();
        std::fs::remove_dir_all(&root).unwrap();

        assert!(result.is_err());
        assert!(registry.read().await.is_empty());
        assert_eq!(entries, 0);
    }

    #[test]
    fn hostile_names_stay_in_download_directory() {
        for name in [
            "../../secret",
            "C:\\Users\\test",
            "CON",
            "...",
            "a:b",
            "NUL.txt",
        ] {
            let result = safe_name(name);
            assert_eq!(std::path::Path::new(&result).components().count(), 1);
            assert!(!result.contains(':'));
            assert!(result.starts_with("file_"));
        }
        assert!(!valid_id("../outside"));
    }
}
