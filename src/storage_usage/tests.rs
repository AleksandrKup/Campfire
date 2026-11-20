use super::*;
struct Fixture {
    root: PathBuf,
}
impl Fixture {
    fn new() -> Self {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join(format!(
                "storage-manager-{}",
                crate::networking::room::random_id()
            ));
        fs::create_dir_all(root.join("DataCampfire/Files/Received/attachment")).unwrap();
        Self { root }
    }
    fn data(&self) -> PathBuf {
        self.root.join("DataCampfire")
    }
    fn downloaded(&self) -> PathBuf {
        self.data().join("Files/Received/attachment/file_copy.bin")
    }
    fn scan(&self) -> Usage {
        scan(&self.data(), &AtomicBool::new(false)).unwrap()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.root).unwrap();
    }
}

#[tokio::test]
async fn a_real_download_holds_the_same_lock_as_the_storage_manager() -> anyhow::Result<()> {
    use crate::networking::{
        files::{Attachment, progress::TransferProgress},
        room::loopback_endpoint_builder,
    };
    const PROTOCOL: &[u8] = b"campfire/storage-lock-test/1";
    let fixture = Fixture::new();
    fs::write(fixture.downloaded(), b"previous completed copy")?;
    let previous = fixture.scan().copies.remove(0);
    let host = loopback_endpoint_builder()?
        .alpns(vec![PROTOCOL.to_vec()])
        .bind()
        .await?;
    let guest = loopback_endpoint_builder()?.bind().await?;
    let outcome = tokio::time::timeout(std::time::Duration::from_secs(8), async {
        let accepting = async { host.accept().await.unwrap().await.unwrap() };
        let (accepted, connected) = tokio::join!(accepting, guest.connect(host.addr(), PROTOCOL));
        let _accepted = accepted;
        let progress = Arc::new(TransferProgress::new(100));
        let attachment = Attachment {
            id: "attachment".into(),
            name: "new.bin".into(),
            size: 100,
            sha256: "0".repeat(64),
        };
        let receiver = tokio::spawn(crate::networking::files::download(
            connected?,
            attachment,
            fixture.data().join("Files"),
            progress.clone(),
        ));
        let waiting = tokio::time::timeout(std::time::Duration::from_secs(3), async {
            loop {
                if fixture.scan().copies.iter().any(LocalCopy::is_partial) {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await;
        let blocked = remove_copy(&fixture.data(), &previous).is_err();
        progress.cancel();
        let interrupted = receiver.await?;
        waiting?;
        assert!(
            blocked,
            "Manager must use the live transfer's lock even for an older copy in the same folder"
        );
        assert!(interrupted.is_err());
        assert_eq!(fs::read(fixture.downloaded())?, b"previous completed copy");
        Ok::<(), anyhow::Error>(())
    })
    .await;
    tokio::join!(host.close(), guest.close());
    outcome??;
    Ok(())
}

#[test]
fn only_known_partial_format_is_listed_and_cleanup_preserves_unknown_partials() {
    let fixture = Fixture::new();
    let known = fixture
        .downloaded()
        .with_file_name(format!(".download-v1-{}.part", "a".repeat(64)));
    let future = fixture
        .downloaded()
        .with_file_name(format!(".download-v2-{}.part", "b".repeat(64)));
    fs::write(&known, b"known prefix").unwrap();
    fs::write(&future, b"future prefix").unwrap();
    let usage = fixture.scan();
    assert_eq!(usage.copies.len(), 1);
    assert!(usage.copies[0].is_partial());
    assert!(usage.copies[0].label().contains("Незавершённая загрузка"));
    remove_copy(&fixture.data(), &usage.copies[0]).unwrap();
    assert!(!known.exists());
    assert_eq!(fs::read(future).unwrap(), b"future prefix");
}

#[test]
fn scan_counts_categories_and_only_completed_received_copies_can_be_removed() {
    let fixture = Fixture::new();
    for (name, payload) in [
        ("Chats/room.jsonl", b"chat".as_slice()),
        ("Settings/settings.json", b"profile"),
        ("Files/Outgoing/id/file_out.bin", b"outgoing"),
        ("Files/Received/attachment/.download-v1.part", b"partial"),
        ("Files/Received/attachment/file_copy.bin", b"copy"),
        ("other.txt", b"other"),
    ] {
        let path = fixture.data().join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, payload).unwrap();
    }
    let usage = fixture.scan();
    assert_eq!(usage.categories[0].bytes, 4);
    assert_eq!(usage.categories[1].bytes, 19);
    assert_eq!(usage.categories[2].bytes, 7);
    assert_eq!(usage.categories[3].bytes, 5);
    assert_eq!(usage.copies.len(), 1);
    remove_copy(&fixture.data(), &usage.copies[0]).unwrap();
    assert!(!fixture.downloaded().exists());
    for name in [
        "Chats/room.jsonl",
        "Settings/settings.json",
        "Files/Outgoing/id/file_out.bin",
        "Files/Received/attachment/.download-v1.part",
    ] {
        assert!(fixture.data().join(name).exists());
    }
}

#[test]
fn a_replaced_same_size_file_and_traversal_are_preserved() {
    let fixture = Fixture::new();
    fs::write(fixture.downloaded(), b"old").unwrap();
    let mut copy = fixture.scan().copies.remove(0);
    fs::rename(fixture.downloaded(), fixture.root.join("previous.bin")).unwrap();
    fs::write(fixture.downloaded(), b"new").unwrap();
    assert!(remove_copy(&fixture.data(), &copy).is_err());
    assert_eq!(fs::read(fixture.downloaded()).unwrap(), b"new");
    copy.relative = PathBuf::from("../previous.bin");
    assert!(remove_copy(&fixture.data(), &copy).is_err());
    assert_eq!(fs::read(fixture.root.join("previous.bin")).unwrap(), b"old");
    assert!(copy_components(Path::new("Files/Outgoing/attachment/file_copy.bin")).is_none());
    assert!(copy_components(Path::new("Files/Received/attachment/metadata.json")).is_none());
}

#[test]
fn an_active_transfer_blocks_deletion_and_a_hard_link_keeps_the_other_name() {
    let fixture = Fixture::new();
    let original = fixture.root.join("original.bin");
    fs::write(&original, b"keep original").unwrap();
    fs::hard_link(&original, fixture.downloaded()).unwrap();
    let copy = fixture.scan().copies.remove(0);
    let lock_path = fixture
        .downloaded()
        .parent()
        .unwrap()
        .join(".download.lock");
    let lock = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(lock_path)
        .unwrap();
    lock.try_lock().unwrap();
    assert!(remove_copy(&fixture.data(), &copy).is_err());
    assert!(fixture.downloaded().exists());
    drop(lock);
    remove_copy(&fixture.data(), &copy).unwrap();
    assert!(!fixture.downloaded().exists());
    assert_eq!(fs::read(original).unwrap(), b"keep original");
}

#[test]
fn cancelled_scan_does_not_modify_files_and_largest_downloads_come_first() {
    let fixture = Fixture::new();
    fs::write(fixture.downloaded(), b"small").unwrap();
    let large = fixture.downloaded().with_file_name("file_large.bin");
    fs::write(&large, [7; 100]).unwrap();
    assert!(scan(&fixture.data(), &AtomicBool::new(true)).is_err());
    assert_eq!(fs::read(fixture.downloaded()).unwrap(), b"small");
    assert_eq!(fs::read(&large).unwrap(), [7; 100]);
    let usage = fixture.scan();
    assert_eq!(usage.copies[0].size(), 100);
    assert_eq!(usage.copies[1].size(), 5);
}
