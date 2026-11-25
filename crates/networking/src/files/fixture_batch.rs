pub(crate) mod tests {
    use super::super::{Registry, prepare, restore};
    use campfire_application::chat::attachment_storage::OutgoingAttachments;
    use campfire_infrastructure::attachments::LocalAttachments;

    pub(crate) async fn a_failed_batch_keeps_sources_and_existing_offers_and_removes_new_snapshots()
    {
        let root = crate::storage::initialize()
            .unwrap()
            .settings
            .join("Diagnostics")
            .join(format!(
                "batch-rollback-{}",
                crate::identifiers::random_id()
            ));
        tokio::fs::create_dir_all(&root).await.unwrap();
        let source = root.join("source.txt");
        tokio::fs::write(&source, b"original").await.unwrap();
        let registry = Registry::default();
        let existing = prepare(source.clone(), root.clone(), registry.clone())
            .await
            .unwrap();
        let storage = LocalAttachments::new(root.clone());
        let result = storage
            .prepare_batch(vec![source.clone(), root.join("missing")], Vec::new())
            .await;
        assert!(result.is_err());
        assert_eq!(tokio::fs::read(&source).await.unwrap(), b"original");
        let entries = registry.read().await;
        assert_eq!(entries.len(), 1);
        assert!(entries.contains_key(&existing.id));
        drop(entries);
        let mut outgoing = tokio::fs::read_dir(root.join("Outgoing")).await.unwrap();
        assert_eq!(
            outgoing
                .next_entry()
                .await
                .unwrap()
                .unwrap()
                .file_name()
                .to_string_lossy(),
            existing.id
        );
        assert!(outgoing.next_entry().await.unwrap().is_none());
        let restored = Registry::default();
        restore(&root, &restored).await.unwrap();
        assert_eq!(restored.read().await.len(), 1);
        assert!(
            storage
                .prepare_batch(vec![source.clone(), source], Vec::new())
                .await
                .is_err()
        );
        assert!(storage.prepare_batch(Vec::new(), Vec::new()).await.is_err());
    }
}
