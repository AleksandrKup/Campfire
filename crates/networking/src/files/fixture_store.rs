use super::{Attachment, Registry};
use campfire_application::chat::attachment_storage::{LocalCopies, OutgoingAttachments};
use campfire_infrastructure::attachments::{LocalAttachments, test_support};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

pub(super) fn existing_download(root: &Path, attachment: &Attachment) -> Option<PathBuf> {
    LocalAttachments::new(root.to_owned()).existing_download(attachment)
}

pub(super) fn existing_outgoing(root: &Path, attachment: &Attachment) -> Option<PathBuf> {
    LocalAttachments::new(root.to_owned()).existing_outgoing(attachment)
}

pub(super) async fn verify_download(root: &Path, attachment: &Attachment) -> anyhow::Result<()> {
    LocalAttachments::new(root.to_owned())
        .verify_download(attachment)
        .await
        .map_err(anyhow::Error::from_boxed)
}

pub(super) async fn prepare(
    path: PathBuf,
    root: PathBuf,
    registry: Registry,
) -> anyhow::Result<Attachment> {
    let snapshot = test_support::prepare(path, &root).await?;
    let attachment = snapshot.attachment;
    registry
        .write()
        .await
        .insert(attachment.id.clone(), (attachment.clone(), snapshot.path));
    Ok(attachment)
}

pub(super) async fn prepare_batch(
    paths: Vec<PathBuf>,
    clipboard_images: Vec<Arc<[u8]>>,
    root: PathBuf,
    registry: Registry,
) -> anyhow::Result<Vec<Attachment>> {
    let batch = LocalAttachments::new(root)
        .prepare_batch(paths, clipboard_images)
        .await
        .map_err(anyhow::Error::from_boxed)?;
    let mut published = registry.write().await;
    Ok(batch
        .snapshots
        .into_iter()
        .map(|snapshot| {
            let attachment = snapshot.attachment;
            published.insert(attachment.id.clone(), (attachment.clone(), snapshot.path));
            attachment
        })
        .collect())
}

pub(super) async fn restore(root: &Path, registry: &Registry) -> anyhow::Result<()> {
    let restored = test_support::restore(root).await?;
    registry
        .write()
        .await
        .extend(restored.into_iter().map(|snapshot| {
            (
                snapshot.attachment.id.clone(),
                (snapshot.attachment, snapshot.path),
            )
        }));
    Ok(())
}
