use sha2::{Digest, Sha256};
use std::{path::PathBuf, sync::Arc, time::Duration};
use tokio::io::AsyncWriteExt;

use super::*;
fn data_entries(directory: &std::path::Path) -> usize {
    std::fs::read_dir(directory)
        .unwrap()
        .filter(|entry| entry.as_ref().unwrap().file_name() != ".download.lock")
        .count()
}
#[test]
fn local_outgoing_preview_lookup_keeps_received_and_outgoing_separate_and_rejects_traversal() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join(format!(
            "local-preview-{}",
            crate::networking::room::random_id()
        ));
    let mut attachment = Attachment {
        id: "image".into(),
        name: "photo.png".into(),
        size: 3,
        sha256: "0".repeat(64),
    };
    let outgoing = root.join("Outgoing").join(&attachment.id);
    std::fs::create_dir_all(&outgoing).unwrap();
    let saved = outgoing.join(safe_name(&attachment.name));
    std::fs::write(&saved, b"png").unwrap();
    assert_eq!(existing_outgoing(&root, &attachment), Some(saved));
    assert!(existing_download(&root, &attachment).is_none());
    let foreign = root.join("Foreign");
    std::fs::create_dir_all(&foreign).unwrap();
    std::fs::write(foreign.join(safe_name(&attachment.name)), b"png").unwrap();
    attachment.id = "../Foreign".into();
    assert!(existing_outgoing(&root, &attachment).is_none());
}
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
        .join(format!(
            "transfer-test-{}",
            crate::networking::room::random_id()
        ));
    let attachment = Attachment {
        id: crate::networking::room::random_id(),
        name: "fixture.bin".into(),
        size: payload.len() as u64,
        sha256: format!("{:x}", Sha256::digest(payload)),
    };
    (root, attachment)
}
fn fixture_header_bytes(attachment: &Attachment) -> Vec<u8> {
    let mut header = serde_json::to_value(attachment).unwrap();
    header["resume_offset"] = 0.into();
    serde_json::to_vec(&header).unwrap()
}
async fn fixture_header(writer: &mut tokio::io::DuplexStream, attachment: &Attachment) {
    let header = fixture_header_bytes(attachment);
    writer.write_u32(header.len() as u32).await.unwrap();
    writer.write_all(&header).await.unwrap();
}
#[tokio::test]
async fn cancellation_waits_for_in_flight_file_creation_before_cleanup() {
    let (root, attachment) = transfer_fixture(b"payload");
    let header = fixture_header_bytes(&attachment);
    let mut stream = (header.len() as u32).to_be_bytes().to_vec();
    stream.extend_from_slice(&header);
    let progress = Arc::new(crate::networking::files::progress::TransferProgress::new(
        attachment.size,
    ));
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
    let remaining = data_entries(&root.join("Received").join(attachment_id));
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
    let progress = crate::networking::files::progress::TransferProgress::new(attachment.size);
    let cancel = async {
        tokio::time::timeout(Duration::from_secs(3), async {
            while progress.snapshot().transferred == 0 {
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
    assert_eq!(data_entries(&directory), 0);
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
    let progress = crate::networking::files::progress::TransferProgress::new(attachment.size);
    let path = receive_download(reader, &attachment, root.clone(), &progress)
        .await
        .unwrap();
    sender.await.unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), payload);
    assert_eq!(
        progress.snapshot().phase,
        crate::networking::files::progress::TransferPhase::Complete
    );
    assert_eq!(progress.snapshot().transferred, attachment.size);
    assert!(path.starts_with(&root));
    let (reader, mut writer) = tokio::io::duplex(1024);
    let offered = attachment.clone();
    let sender = tokio::spawn(async move {
        fixture_header(&mut writer, &offered).await;
        let _ = writer.write_all(&payload).await;
    });
    let retry = crate::networking::files::progress::TransferProgress::new(attachment.size);
    assert!(
        receive_download(reader, &attachment, root.clone(), &retry)
            .await
            .is_err()
    );
    sender.await.unwrap();
    assert_eq!(data_entries(path.parent().unwrap()), 1);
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
    let progress = crate::networking::files::progress::TransferProgress::new(attachment.size);
    assert!(
        receive_download(reader, &attachment, root.clone(), &progress)
            .await
            .is_err()
    );
    sender.await.unwrap();
    assert_eq!(data_entries(&root.join("Received").join(attachment.id)), 0);
    std::fs::remove_dir_all(root).unwrap();
}
#[test]
fn downloaded_attachment_is_found_after_restart() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join(format!(
            "download-restore-test-{}",
            crate::networking::room::random_id()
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
        .join(format!(
            "files-test-{}",
            crate::networking::room::random_id()
        ));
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
