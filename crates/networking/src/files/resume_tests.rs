use super::progress::{TransferPhase, TransferProgress};
use super::*;
use campfire_application::chat::attachment_storage::{DownloadStorage, PendingDownload};
use campfire_infrastructure::attachments::{LocalAttachments, test_support::partial_path};
use sha2::{Digest, Sha256};
use std::{path::PathBuf, sync::Arc, time::Duration};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

struct Fixture {
    root: PathBuf,
    attachment: Attachment,
    payload: Vec<u8>,
}
impl Fixture {
    fn new(size: usize) -> Self {
        let payload: Vec<u8> = (0..size).map(|index| (index % 251) as u8).collect();
        Self {
            root: crate::storage::test_fixture_root()
                .join(format!("file-resume-{}", crate::identifiers::random_id())),
            attachment: Attachment {
                id: "synthetic-attachment".into(),
                name: "test.bin".into(),
                size: size as u64,
                sha256: format!("{:x}", Sha256::digest(&payload)),
            },
            payload,
        }
    }
    fn partial(&self) -> PathBuf {
        partial_path(&self.root, &self.attachment).unwrap()
    }
    fn progress(&self) -> TransferProgress {
        TransferProgress::new(self.attachment.size)
    }
    fn seed(&self, bytes: &[u8]) {
        std::fs::create_dir_all(self.partial().parent().unwrap()).unwrap();
        std::fs::write(self.partial(), bytes).unwrap();
    }
    fn response(&self, offset: Option<u64>, payload: &[u8]) -> std::io::Cursor<Vec<u8>> {
        let mut header = serde_json::to_value(&self.attachment).unwrap();
        if let Some(offset) = offset {
            header["resume_offset"] = offset.into();
        }
        let header = serde_json::to_vec(&header).unwrap();
        let mut bytes = (header.len() as u32).to_be_bytes().to_vec();
        bytes.extend(header);
        bytes.extend(payload);
        std::io::Cursor::new(bytes)
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        if self.root.exists() {
            std::fs::remove_dir_all(&self.root).unwrap();
        }
    }
}

pub(crate) async fn a_long_outgoing_snapshot_survives_restart_and_keeps_older_downloads_visible() {
    let fixture = Fixture::new(10);
    let root = fixture.root.join("Files");
    std::fs::create_dir_all(&fixture.root).unwrap();
    let name = format!("{}.txt", "x".repeat(146));
    let source = fixture.root.join(&name);
    std::fs::write(&source, &fixture.payload).unwrap();
    let attachment = prepare(source.clone(), root.clone(), Registry::default())
        .await
        .unwrap();
    assert_eq!(attachment.name, format!("file_{name}"));
    let snapshot = root
        .join("Outgoing")
        .join(&attachment.id)
        .join(&attachment.name);
    assert_eq!(
        existing_outgoing(&root, &attachment).as_ref(),
        Some(&snapshot)
    );
    let restored = Registry::default();
    restore(&root, &restored).await.unwrap();
    let (_, restored_snapshot) = restored.read().await.get(&attachment.id).unwrap().clone();
    assert_eq!(std::fs::read(restored_snapshot).unwrap(), fixture.payload);

    // Existing receivers applied the 150-character limit to the wire name.
    let old_download = root
        .join("Received")
        .join(&attachment.id)
        .join(attachment.name.chars().take(150).collect::<String>());
    std::fs::create_dir_all(old_download.parent().unwrap()).unwrap();
    std::fs::write(&old_download, &fixture.payload).unwrap();
    assert_eq!(existing_download(&root, &attachment), Some(old_download));
    verify_download(&root, &attachment).await.unwrap();
    assert!(
        prepare_batch(
            vec![source, fixture.root.join("missing")],
            Vec::new(),
            root.clone(),
            restored
        )
        .await
        .is_err()
    );
    assert_eq!(std::fs::read_dir(root.join("Outgoing")).unwrap().count(), 1);
}

pub(crate) async fn restoring_outgoing_files_skips_an_oversized_descriptor_and_keeps_the_next_offer()
 {
    let fixture = Fixture::new(10);
    std::fs::create_dir_all(&fixture.root).unwrap();
    let root = fixture.root.join("Files");
    let source = fixture.root.join("sample.txt");
    std::fs::write(&source, &fixture.payload).unwrap();
    let registry = Registry::default();
    let damaged = prepare(source.clone(), root.clone(), registry.clone())
        .await
        .unwrap();
    let valid = prepare(source, root.clone(), registry).await.unwrap();
    let descriptor = root.join("Outgoing").join(damaged.id).join("metadata.json");
    let mut bytes = std::fs::read(&descriptor).unwrap();
    bytes.resize(4097, b' ');
    std::fs::write(&descriptor, bytes).unwrap();
    let restored = Registry::default();
    restore(&root, &restored).await.unwrap();
    let offers = restored.read().await;
    assert_eq!(offers.len(), 1);
    assert!(offers.contains_key(&valid.id));
    assert_eq!(std::fs::metadata(descriptor).unwrap().len(), 4097);
}

pub(crate) async fn long_unicode_names_fit_windows_and_previously_valid_names_stay_stable() {
    let fixture = Fixture::new(10);
    std::fs::create_dir_all(&fixture.root).unwrap();
    let name = native_filename(format!("{}.bin", "🔥".repeat(125)));
    let source = fixture.root.join(&name);
    std::fs::write(&source, &fixture.payload).unwrap();
    let attachment = prepare(source, fixture.root.join("Files"), Registry::default())
        .await
        .unwrap();
    assert!(attachment.name.encode_utf16().count() <= 255);
    assert_eq!(safe_name(&attachment.name), attachment.name);
    assert!(existing_outgoing(&fixture.root.join("Files"), &attachment).is_some());
    let previous = format!("file_{}", "🔥".repeat(124));
    assert_eq!(previous.encode_utf16().count(), 253);
    assert_eq!(safe_name(&previous), previous);
    let edge = safe_name(&format!("{}. x", "🔥".repeat(124)));
    assert_eq!(safe_name(&edge), edge);
    assert!(!edge.ends_with([' ', '.']));
}

pub(crate) async fn interrupted_transfer_resumes_a_saved_prefix_and_excludes_it_from_transfer_speed()
 {
    let fixture = Fixture::new(128 * 1024);
    let interrupted = fixture.progress();
    assert!(
        receive_download(
            fixture.response(Some(0), &fixture.payload[..32 * 1024]),
            &fixture.attachment,
            fixture.root.clone(),
            &interrupted
        )
        .await
        .is_err()
    );
    assert_eq!(
        std::fs::read(fixture.partial()).unwrap(),
        fixture.payload[..32 * 1024]
    );
    // Closing a room during prefix hashing or while waiting for the next chunk
    // must release the file lock and preserve all verified bytes for the next try.
    let paused = fixture.progress();
    paused.pause_download();
    assert!(
        receive_download(
            tokio::io::empty(),
            &fixture.attachment,
            fixture.root.clone(),
            &paused
        )
        .await
        .is_err()
    );
    let prefix = 32 * 1024;
    assert_eq!(
        std::fs::read(fixture.partial()).unwrap(),
        fixture.payload[..prefix]
    );
    let paused = fixture.progress();
    let (mut writer, reader) = tokio::io::duplex(8192);
    let response = fixture.response(Some(prefix as u64), &fixture.payload[prefix..prefix + 1024]);
    let pause = async {
        writer.write_all(response.get_ref()).await.unwrap();
        while paused.snapshot().transferred < (prefix + 1024) as u64 {
            tokio::task::yield_now().await;
        }
        paused.pause_download();
    };
    let (result, ()) = tokio::time::timeout(Duration::from_secs(5), async {
        tokio::join!(
            receive_download(reader, &fixture.attachment, fixture.root.clone(), &paused),
            pause
        )
    })
    .await
    .unwrap();
    assert!(result.is_err());
    let prefix = prefix + 1024;
    assert_eq!(
        std::fs::read(fixture.partial()).unwrap(),
        fixture.payload[..prefix]
    );
    let resumed = fixture.progress();
    let path = receive_download(
        fixture.response(Some(prefix as u64), &fixture.payload[prefix..]),
        &fixture.attachment,
        fixture.root.clone(),
        &resumed,
    )
    .await
    .unwrap();
    assert_eq!(std::fs::read(path).unwrap(), fixture.payload);
    assert!(!fixture.partial().exists());
    let state = resumed.snapshot();
    assert_eq!(state.phase, TransferPhase::Complete);
    assert_eq!(state.resumed, prefix as u64);
    assert_eq!(state.transferred, fixture.attachment.size);
    let progress = TransferProgress::new(100);
    progress.resume_from(80);
    assert_eq!(progress.snapshot().bytes_per_second, 0.0);
    progress.advance(20);
    assert_eq!(progress.snapshot().transferred, 100);
}

pub(crate) async fn zero_offset_starts_a_new_file_and_missing_offset_preserves_a_saved_prefix() {
    for size in [0, 100] {
        let fixture = Fixture::new(size);
        let progress = fixture.progress();
        let path = receive_download(
            fixture.response(Some(0), &fixture.payload),
            &fixture.attachment,
            fixture.root.clone(),
            &progress,
        )
        .await
        .unwrap();
        assert_eq!(std::fs::read(path).unwrap(), fixture.payload);
        assert_eq!(progress.snapshot().resumed, 0);
    }
    let fixture = Fixture::new(100);
    fixture.seed(&fixture.payload[..30]);
    assert!(
        receive_download(
            fixture.response(None, &fixture.payload),
            &fixture.attachment,
            fixture.root.clone(),
            &fixture.progress()
        )
        .await
        .is_err()
    );
    assert_eq!(
        std::fs::read(fixture.partial()).unwrap(),
        fixture.payload[..30]
    );
    assert!(
        receive_download(
            fixture.response(Some(0), &fixture.payload),
            &fixture.attachment,
            fixture.root.clone(),
            &fixture.progress()
        )
        .await
        .is_err()
    );
    assert_eq!(
        std::fs::read(fixture.partial()).unwrap(),
        fixture.payload[..30]
    );
}

pub(crate) async fn receiving_a_long_unicode_filename_publishes_and_keeps_an_existing_copy() {
    #[cfg(windows)]
    use std::os::windows::ffi::OsStrExt;
    let mut fixture = Fixture::new(100);
    fixture.attachment.name = safe_name(&format!("{}.bin", "🔥".repeat(125)));
    let expected = fixture
        .root
        .join("Received")
        .join(&fixture.attachment.id)
        .join(native_filename(safe_name(&fixture.attachment.name)));
    #[cfg(windows)]
    assert!(expected.as_os_str().encode_wide().count() > 260);
    #[cfg(target_os = "linux")]
    assert!(expected.file_name().unwrap().len() <= 255);
    let path = receive_download(
        fixture.response(Some(0), &fixture.payload),
        &fixture.attachment,
        fixture.root.clone(),
        &fixture.progress(),
    )
    .await
    .unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), fixture.payload);
    assert!(
        receive_download(
            fixture.response(Some(0), &fixture.payload),
            &fixture.attachment,
            fixture.root.clone(),
            &fixture.progress()
        )
        .await
        .is_err()
    );
    assert_eq!(std::fs::read(path).unwrap(), fixture.payload);
}

pub(crate) async fn corrupt_prefix_is_discarded_and_invalid_offsets_preserve_the_existing_partial()
{
    let fixture = Fixture::new(100);
    fixture.seed(&[255; 30]);
    assert!(
        receive_download(
            fixture.response(Some(30), &fixture.payload[30..]),
            &fixture.attachment,
            fixture.root.clone(),
            &fixture.progress()
        )
        .await
        .is_err()
    );
    assert!(!fixture.partial().exists());
    fixture.seed(&fixture.payload[..30]);
    for offset in [29, 101, u64::MAX] {
        assert!(
            receive_download(
                fixture.response(Some(offset), &[]),
                &fixture.attachment,
                fixture.root.clone(),
                &fixture.progress()
            )
            .await
            .is_err()
        );
        assert_eq!(
            std::fs::read(fixture.partial()).unwrap(),
            fixture.payload[..30]
        );
    }
    let original = fixture.partial();
    let mut changed = fixture.attachment.clone();
    changed.name = "another-name.bin".into();
    assert_ne!(partial_path(&fixture.root, &changed).unwrap(), original);
    changed = fixture.attachment.clone();
    changed.size += 1;
    assert_ne!(partial_path(&fixture.root, &changed).unwrap(), original);
    changed.sha256 = "../outside".into();
    assert!(partial_path(&fixture.root, &changed).is_err());
}

pub(crate) async fn concurrent_downloads_and_final_file_races_never_overwrite_completed_data() {
    let fixture = Fixture::new(100);
    let storage = LocalAttachments::new(fixture.root.clone());
    let partial = storage
        .begin_download(&fixture.attachment, &|| None)
        .await
        .unwrap();
    assert!(
        storage
            .begin_download(&fixture.attachment, &|| None)
            .await
            .is_err()
    );
    let destination = fixture
        .root
        .join("Received")
        .join(&fixture.attachment.id)
        .join(native_filename(safe_name(&fixture.attachment.name)));
    std::fs::write(&destination, b"keep existing data").unwrap();
    assert!(partial.publish().await.is_err());
    assert_eq!(std::fs::read(destination).unwrap(), b"keep existing data");
    assert!(fixture.partial().exists());
}

pub(crate) async fn explicit_cancellation_discards_a_preexisting_prefix_and_does_not_create_a_final_file()
 {
    let fixture = Fixture::new(100);
    fixture.seed(&fixture.payload[..30]);
    // Cancel in the session before the room actor even dequeues the request.
    let request = super::DownloadRequest::from(fixture.attachment.clone());
    let storage = LocalAttachments::new(fixture.root.clone());
    assert!(!request.discard_cancelled(&storage).await);
    assert_eq!(
        std::fs::read(fixture.partial()).unwrap(),
        fixture.payload[..30]
    );
    request.progress().cancel();
    let progress = request.progress();
    progress.pause_download();
    assert!(request.discard_cancelled(&storage).await);
    assert!(progress.is_cancelled());
    assert!(!fixture.partial().exists());

    // The same early cancellation must win if the worker has already started.
    fixture.seed(&fixture.payload[..30]);
    assert!(
        receive_download(
            fixture.response(Some(30), &fixture.payload[30..]),
            &fixture.attachment,
            fixture.root.clone(),
            &progress
        )
        .await
        .is_err()
    );
    assert!(!fixture.partial().exists());
    assert!(existing_download(&fixture.root, &fixture.attachment).is_none());
}

pub(crate) async fn real_quic_sender_resumes_an_interruption_and_accepts_an_explicit_zero_offset()
-> anyhow::Result<()> {
    use crate::room::loopback_endpoint_builder;
    const PROTOCOL: &[u8] = b"campfire/file-resume-test/1";
    let fixture = Fixture::new(256 * 1024);
    std::fs::create_dir_all(&fixture.root)?;
    let source = fixture.root.join("source.bin");
    std::fs::write(&source, &fixture.payload)?;
    let registry = Registry::default();
    registry.write().await.insert(
        fixture.attachment.id.clone(),
        (fixture.attachment.clone(), source),
    );
    let host = loopback_endpoint_builder()?
        .alpns(vec![PROTOCOL.to_vec()])
        .bind()
        .await?;
    let guest = loopback_endpoint_builder()?.bind().await?;
    let result = tokio::time::timeout(Duration::from_secs(12), async {
        let accepting = async { host.accept().await.unwrap().await.unwrap() };
        let (accepted, connected) = tokio::join!(accepting, guest.connect(host.addr(), PROTOCOL));
        let connected = connected?;
        let interruption = accepted.clone();
        let truncated = fixture
            .response(Some(0), &fixture.payload[..128 * 1024])
            .into_inner();
        let partial_sender = tokio::spawn(async move {
            let (mut response, mut request) = interruption.accept_bi().await?;
            let request = request.read_to_end(256).await?;
            anyhow::ensure!(
                request.ends_with(&0_u64.to_be_bytes()),
                "Initial request must start at zero"
            );
            response.write_all(&truncated).await?;
            response.finish()?;
            Ok::<(), anyhow::Error>(())
        });
        let interrupted = Arc::new(fixture.progress());
        assert!(
            download(
                connected.clone(),
                fixture.attachment.clone(),
                &LocalAttachments::new(fixture.root.clone()),
                interrupted.clone()
            )
            .await
            .is_err()
        );
        partial_sender.await??;
        assert!(matches!(
            interrupted.snapshot().phase,
            TransferPhase::Failed(_)
        ));
        assert_eq!(
            std::fs::read(fixture.partial())?,
            fixture.payload[..128 * 1024]
        );
        serve(accepted, registry, super::uploads::Uploads::default());
        let progress = Arc::new(fixture.progress());
        let path = download(
            connected.clone(),
            fixture.attachment.clone(),
            &LocalAttachments::new(fixture.root.clone()),
            progress.clone(),
        )
        .await?;
        assert_eq!(std::fs::read(path)?, fixture.payload);
        assert_eq!(progress.snapshot().resumed, 128 * 1024);
        let (mut invalid, mut invalid_response) = connected.open_bi().await?;
        invalid
            .write_u32(fixture.attachment.id.len() as u32)
            .await?;
        invalid.write_all(fixture.attachment.id.as_bytes()).await?;
        invalid.write_u64(fixture.attachment.size + 1).await?;
        invalid.finish()?;
        assert!(
            tokio::time::timeout(Duration::from_secs(3), invalid_response.read_u32())
                .await?
                .is_err()
        );
        let (mut request, mut response) = connected.open_bi().await?;
        request
            .write_u32(fixture.attachment.id.len() as u32)
            .await?;
        request.write_all(fixture.attachment.id.as_bytes()).await?;
        request.write_u64(0).await?;
        request.finish()?;
        let length = response.read_u32().await?;
        let mut header = vec![0; length as usize];
        response.read_exact(&mut header).await?;
        let value: serde_json::Value = serde_json::from_slice(&header)?;
        assert_eq!(value["resume_offset"], 0);
        let received_header: Attachment = serde_json::from_value(value)?;
        assert_eq!(received_header, fixture.attachment);
        assert_eq!(
            response.read_to_end(fixture.payload.len() + 1).await?,
            fixture.payload
        );
        Ok::<(), anyhow::Error>(())
    })
    .await;
    tokio::join!(host.close(), guest.close());
    result??;
    Ok(())
}

pub(crate) async fn cancelling_one_upload_does_not_interrupt_another_recipient()
-> anyhow::Result<()> {
    use crate::room::loopback_endpoint_builder;
    use iroh::endpoint::{Connection, QuicTransportConfig, RecvStream};
    const PROTOCOL: &[u8] = b"campfire/upload-progress-test/1";

    async fn connect(
        host: &iroh::Endpoint,
        guest: &iroh::Endpoint,
        registry: &Registry,
        uploads: &super::uploads::Uploads,
    ) -> anyhow::Result<Connection> {
        let accepting = async { host.accept().await.expect("Incoming connection").await };
        let (accepted, connected) = tokio::join!(accepting, guest.connect(host.addr(), PROTOCOL));
        serve(accepted?, registry.clone(), uploads.clone());
        Ok(connected?)
    }

    async fn request(
        connection: &Connection,
        attachment: &Attachment,
        offset: u64,
    ) -> anyhow::Result<RecvStream> {
        let (mut request, mut response) = connection.open_bi().await?;
        request.write_u32(attachment.id.len() as u32).await?;
        request.write_all(attachment.id.as_bytes()).await?;
        request.write_u64(offset).await?;
        request.finish()?;
        let length = response.read_u32().await?;
        assert!(length <= 4096);
        let mut header = vec![0; length as usize];
        response.read_exact(&mut header).await?;
        let header: serde_json::Value = serde_json::from_slice(&header)?;
        assert_eq!(header["resume_offset"], offset);
        Ok(response)
    }

    let fixture = Fixture::new(512 * 1024);
    std::fs::create_dir_all(&fixture.root)?;
    let source = fixture.root.join("source.bin");
    std::fs::write(&source, &fixture.payload)?;
    let registry = Registry::default();
    registry.write().await.insert(
        fixture.attachment.id.clone(),
        (fixture.attachment.clone(), source),
    );
    let uploads = super::uploads::Uploads::default();
    let host = loopback_endpoint_builder()?
        .alpns(vec![PROTOCOL.to_vec()])
        .transport_config(
            QuicTransportConfig::builder()
                .send_window(64 * 1024)
                .build(),
        )
        .bind()
        .await?;
    let first = loopback_endpoint_builder()?
        .transport_config(
            QuicTransportConfig::builder()
                .stream_receive_window((64 * 1024_u32).into())
                .build(),
        )
        .bind()
        .await?;
    let second = loopback_endpoint_builder()?.bind().await?;
    let result = tokio::time::timeout(Duration::from_secs(12), async {
        let first_connection = connect(&host, &first, &registry, &uploads).await?;
        let second_connection = connect(&host, &second, &registry, &uploads).await?;
        let mut stopped = request(&first_connection, &fixture.attachment, 0).await?;
        let offset = fixture.attachment.size - 32 * 1024;
        let mut continuing = request(&second_connection, &fixture.attachment, offset).await?;
        let rows = uploads.for_attachment(&fixture.attachment.id);
        assert_eq!(rows.len(), 2);
        let first_id = first.id().to_string();
        let second_id = second.id().to_string();
        let first_progress = &rows
            .iter()
            .find(|upload| upload.peer_id == first_id)
            .unwrap()
            .progress;
        let second_progress = &rows
            .iter()
            .find(|upload| upload.peer_id == second_id)
            .unwrap()
            .progress;
        while first_progress.snapshot().transferred == 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        let in_flight = first_progress.snapshot();
        assert_eq!(in_flight.phase, TransferPhase::Sending);
        assert!(in_flight.transferred < in_flight.total);
        first_progress.cancel();
        assert!(stopped.read_to_end(fixture.payload.len()).await.is_err());
        assert_eq!(
            continuing.read_to_end(32 * 1024 + 1).await?,
            fixture.payload[offset as usize..]
        );
        while first_progress.snapshot().phase.active() || second_progress.snapshot().phase.active()
        {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert_eq!(first_progress.snapshot().phase, TransferPhase::Cancelled);
        let completed = second_progress.snapshot();
        assert_eq!(completed.phase, TransferPhase::Complete);
        assert_eq!(completed.resumed, offset);
        assert_eq!(completed.transferred, fixture.attachment.size);
        assert!(completed.bytes_per_second > 0.0);
        uploads.publish(
            "published-message".into(),
            vec![fixture.attachment.id.clone()],
        );
        let mut revoked = request(&first_connection, &fixture.attachment, 0).await?;
        let progress = uploads
            .for_attachment(&fixture.attachment.id)
            .into_iter()
            .find(|upload| upload.peer_id == first_id && upload.progress.is_active())
            .expect("The flow-controlled upload is still active")
            .progress;
        uploads.revoke_message("published-message");
        assert!(revoked.read_to_end(fixture.payload.len()).await.is_err());
        assert!(
            request(&second_connection, &fixture.attachment, 0)
                .await
                .is_err()
        );
        while progress.is_active() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert_eq!(progress.snapshot().phase, TransferPhase::Cancelled);
        Ok::<(), anyhow::Error>(())
    })
    .await;
    tokio::join!(host.close(), first.close(), second.close());
    result??;
    Ok(())
}
