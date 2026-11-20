use super::partial::{PartialDownload, partial_path};
use super::progress::{TransferPhase, TransferProgress};
use super::*;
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
            root: PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("target")
                .join(format!(
                    "file-resume-{}",
                    crate::networking::room::random_id()
                )),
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

#[tokio::test]
async fn long_unicode_names_fit_windows_and_previously_valid_names_stay_stable() {
    let fixture = Fixture::new(10);
    std::fs::create_dir_all(&fixture.root).unwrap();
    let name = format!("{}.bin", "🔥".repeat(125));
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

#[tokio::test]
async fn interrupted_transfer_resumes_a_saved_prefix_and_excludes_it_from_transfer_speed() {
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
    let resumed = fixture.progress();
    let path = receive_download(
        fixture.response(Some(32 * 1024), &fixture.payload[32 * 1024..]),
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
    assert_eq!(state.resumed, 32 * 1024);
    assert_eq!(state.received, fixture.attachment.size);
    let progress = TransferProgress::new(100);
    progress.resume_from(80);
    assert_eq!(progress.snapshot().bytes_per_second, 0.0);
    progress.advance(20);
    assert_eq!(progress.snapshot().received, 100);
}

#[tokio::test]
async fn zero_offset_starts_a_new_file_and_missing_offset_preserves_a_saved_prefix() {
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

#[tokio::test]
async fn receiving_a_long_unicode_filename_publishes_and_keeps_an_existing_copy() {
    use std::os::windows::ffi::OsStrExt;
    let mut fixture = Fixture::new(100);
    fixture.attachment.name = safe_name(&format!("{}.bin", "🔥".repeat(125)));
    let expected = fixture
        .root
        .join("Received")
        .join(&fixture.attachment.id)
        .join(safe_name(&fixture.attachment.name));
    assert!(expected.as_os_str().encode_wide().count() > 260);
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

#[tokio::test]
async fn corrupt_prefix_is_discarded_and_invalid_offsets_preserve_the_existing_partial() {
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

#[tokio::test]
async fn concurrent_downloads_and_final_file_races_never_overwrite_completed_data() {
    let fixture = Fixture::new(100);
    let partial = PartialDownload::open(&fixture.root, &fixture.attachment, &fixture.progress())
        .await
        .unwrap();
    assert!(
        PartialDownload::open(&fixture.root, &fixture.attachment, &fixture.progress())
            .await
            .is_err()
    );
    std::fs::write(&partial.destination, b"keep existing data").unwrap();
    let destination = partial.destination.clone();
    assert!(partial.publish().await.is_err());
    assert_eq!(std::fs::read(destination).unwrap(), b"keep existing data");
    assert!(fixture.partial().exists());
}

#[tokio::test]
async fn explicit_cancellation_discards_a_preexisting_prefix_and_does_not_create_a_final_file() {
    let fixture = Fixture::new(100);
    fixture.seed(&fixture.payload[..30]);
    let progress = fixture.progress();
    progress.cancel();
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

#[tokio::test]
async fn real_quic_sender_resumes_an_interruption_and_accepts_an_explicit_zero_offset()
-> anyhow::Result<()> {
    use crate::networking::room::loopback_endpoint_builder;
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
                fixture.root.clone(),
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
        serve(accepted, registry);
        let progress = Arc::new(fixture.progress());
        let path = download(
            connected.clone(),
            fixture.attachment.clone(),
            fixture.root.clone(),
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
