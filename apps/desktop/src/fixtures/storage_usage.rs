mod tests {
    use crate::storage::test_fixture_root;
    use campfire_application::storage::{Error, Event, Inventory, Request, Workspace as _};
    use campfire_infrastructure::storage_usage::{Workspace, test_support};
    use std::{fs, path::PathBuf, sync::Arc, time::Duration};

    #[test]
    fn deleting_a_copy_requires_the_current_inventory() {
        test_support::deleting_a_copy_requires_the_current_inventory(&test_fixture_root());
    }

    #[test]
    fn only_known_partial_format_is_listed_and_cleanup_preserves_unknown_partials() {
        test_support::only_known_partial_format_is_listed_and_cleanup_preserves_unknown_partials(
            &test_fixture_root(),
        );
    }

    #[test]
    fn scan_counts_categories_and_only_completed_received_copies_can_be_removed() {
        test_support::scan_counts_categories_and_only_completed_received_copies_can_be_removed(
            &test_fixture_root(),
        );
    }

    #[test]
    fn a_replaced_same_size_file_and_traversal_are_preserved() {
        test_support::a_replaced_same_size_file_and_traversal_are_preserved(&test_fixture_root());
    }

    #[test]
    fn an_active_transfer_blocks_deletion_and_a_hard_link_keeps_the_other_name() {
        test_support::an_active_transfer_blocks_deletion_and_a_hard_link_keeps_the_other_name(
            &test_fixture_root(),
        );
    }

    #[test]
    fn cancelled_scan_does_not_modify_files_and_largest_downloads_come_first() {
        test_support::cancelled_scan_does_not_modify_files_and_largest_downloads_come_first(
            &test_fixture_root(),
        );
    }

    struct DownloadFixture {
        directory: PathBuf,
        completed: PathBuf,
    }

    impl DownloadFixture {
        fn new() -> std::io::Result<Self> {
            let directory = test_fixture_root().join(crate::identifiers::random_id());
            let completed = directory.join("Files/Received/attachment/file_copy.bin");
            fs::create_dir_all(directory.join("Files/Received/attachment"))?;
            Ok(Self {
                directory,
                completed,
            })
        }
    }

    impl Drop for DownloadFixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.directory);
        }
    }

    async fn next_event(workspace: &mut Workspace) -> anyhow::Result<Event> {
        Ok(tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                if let Some(event) = workspace.poll() {
                    break event;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await?)
    }

    async fn scan(workspace: &mut Workspace) -> anyhow::Result<Inventory> {
        workspace.submit(Request::Scan)?;
        match next_event(workspace).await? {
            Event::Scanned(inventory) => Ok(inventory),
            _ => anyhow::bail!("test storage scan did not return an inventory"),
        }
    }

    #[tokio::test]
    async fn a_real_download_holds_the_same_lock_as_the_storage_manager() -> anyhow::Result<()> {
        use crate::{
            chat::attachments::Attachment,
            networking::{files, room::loopback_endpoint_builder},
        };
        const PROTOCOL: &[u8] = b"campfire/storage-lock-test/1";
        let fixture = DownloadFixture::new()?;
        let original = b"previous completed copy";
        fs::write(&fixture.completed, original)?;
        let mut storage = Workspace::start(fixture.directory.clone())?;
        let previous = scan(&mut storage).await?.copies[0].id;
        // A second inventory observes the transfer without replacing the selection.
        let mut observer = Workspace::start(fixture.directory.clone())?;

        let host = loopback_endpoint_builder()?
            .alpns(vec![PROTOCOL.to_vec()])
            .bind()
            .await?;
        let guest = loopback_endpoint_builder()?.bind().await?;
        let outcome = tokio::time::timeout(Duration::from_secs(8), async {
            let accepting = async { host.accept().await.unwrap().await.unwrap() };
            let (accepted, connected) = tokio::join!(accepting, guest.connect(host.addr(), PROTOCOL));
            let _accepted = accepted;
            let progress = Arc::new(files::progress::TransferProgress::new(100));
            let attachment = Attachment {
                id: "attachment".into(),
                name: "new.bin".into(),
                size: 100,
                sha256: "0".repeat(64),
            };
            let attachment_files = campfire_infrastructure::attachments::LocalAttachments::new(
                fixture.directory.join("Files"),
            );
            let connection = connected?;
            let transfer_progress = progress.clone();
            let transfer = tokio::spawn(async move {
                files::download(connection, attachment, &attachment_files, transfer_progress).await
            });
            let waiting = tokio::time::timeout(Duration::from_secs(3), async {
                loop {
                    if scan(&mut observer).await?.copies.iter().any(|copy| copy.partial) {
                        return Ok::<(), anyhow::Error>(());
                    }
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            })
            .await;
            let deletion = async {
                storage.submit(Request::Remove(previous))?;
                next_event(&mut storage).await
            }
            .await;
            progress.cancel();
            let interrupted = transfer.await?;
            waiting??;
            assert!(
                matches!(deletion?, Event::Failed(Error::Remove)),
                "Manager must use the live transfer's lock even for an older copy in the same folder"
            );
            assert!(interrupted.is_err());
            assert_eq!(fs::read(&fixture.completed)?, original);
            Ok::<(), anyhow::Error>(())
        })
        .await;
        tokio::join!(host.close(), guest.close());
        outcome??;
        Ok(())
    }
}
