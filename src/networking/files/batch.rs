use super::{Attachment, Registry};
use anyhow::{Result, ensure};
use std::{collections::HashSet, path::PathBuf, sync::Arc};

/// Publish all snapshots together. A failed source never sends a partial message.
pub(crate) async fn prepare_batch(
    paths: Vec<PathBuf>,
    clipboard_images: Vec<Arc<[u8]>>,
    root: PathBuf,
    registry: Registry,
) -> Result<Vec<Attachment>> {
    let count = paths.len() + clipboard_images.len();
    ensure!(
        (1..=crate::chat::attachments::MAX_ATTACHMENTS).contains(&count),
        "Выберите от 1 до {} файлов",
        crate::chat::attachments::MAX_ATTACHMENTS
    );
    let mut unique = HashSet::new();
    ensure!(
        paths.iter().all(|path| unique.insert(path)),
        "Один файл выбран несколько раз"
    );
    let staged = Registry::default();
    let mut attachments = Vec::new();
    enum Source {
        File(PathBuf),
        Image(Arc<[u8]>),
    }
    let paths = paths.into_iter().map(Source::File);
    let images = clipboard_images.into_iter().map(Source::Image);
    for source in paths.chain(images) {
        let prepared = match source {
            Source::File(path) => super::prepare(path, root.clone(), staged.clone()).await,
            Source::Image(image) => {
                super::local::prepare_snapshot(
                    super::CLIPBOARD_IMAGE_NAME.into(),
                    std::future::ready(Ok(image.as_ref())),
                    root.clone(),
                    staged.clone(),
                )
                .await
            }
        };
        match prepared {
            Ok(attachment) => attachments.push(attachment),
            Err(error) => {
                // Only fresh random IDs returned by our own prepare belong to
                // this batch. No original or previously offered file is touched.
                for attachment in &attachments {
                    let directory = root.join("Outgoing").join(&attachment.id);
                    if let Some(path) = super::existing_outgoing(&root, attachment) {
                        let _ = tokio::fs::remove_file(path).await;
                    }
                    let _ = tokio::fs::remove_file(directory.join("metadata.json")).await;
                    let _ = tokio::fs::remove_dir(directory).await;
                }
                return Err(error.context("Сообщение с файлами не отправлено"));
            }
        }
    }
    registry.write().await.extend(staged.write().await.drain());
    Ok(attachments)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_failed_batch_keeps_sources_and_existing_offers_and_removes_new_snapshots() {
        let root = crate::storage::DataPaths::initialize()
            .unwrap()
            .settings
            .join("Diagnostics")
            .join(format!(
                "batch-rollback-{}",
                crate::networking::room::random_id()
            ));
        tokio::fs::create_dir_all(&root).await.unwrap();
        let source = root.join("source.txt");
        tokio::fs::write(&source, b"original").await.unwrap();
        let registry = Registry::default();
        let existing = super::super::prepare(source.clone(), root.clone(), registry.clone())
            .await
            .unwrap();
        let result = prepare_batch(
            vec![source.clone(), root.join("missing")],
            Vec::new(),
            root.clone(),
            registry.clone(),
        )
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
        super::super::restore(&root, &restored).await.unwrap();
        assert_eq!(restored.read().await.len(), 1);
        assert!(
            prepare_batch(
                vec![source.clone(), source],
                Vec::new(),
                root.clone(),
                registry.clone()
            )
            .await
            .is_err()
        );
        assert!(
            prepare_batch(Vec::new(), Vec::new(), root, registry)
                .await
                .is_err()
        );
    }
}
