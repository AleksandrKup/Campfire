//! Prepare independent local snapshots before the network can offer a batch.

use super::{CLIPBOARD_IMAGE_NAME, LocalAttachments, native_filename, safe_name};
use crate::attachment_preview;
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use campfire_application::chat::attachment_storage::{
    AttachmentIoError, OutgoingAttachments, PreparedAttachment, PreparedBatch,
};
use campfire_domain::chat::{
    attachments::{Attachment, MAX_ATTACHMENTS},
    image_previews::{ImagePreviews, MAX_PREVIEWS},
};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    future::{Future, ready},
    path::{Path, PathBuf},
    sync::Arc,
};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};

const COPY_BUFFER_BYTES: usize = 64 * 1024;
const DESCRIPTOR_NAME: &str = "metadata.json";

impl OutgoingAttachments for LocalAttachments {
    async fn prepare_batch(
        &self,
        paths: Vec<PathBuf>,
        clipboard_images: Vec<Arc<[u8]>>,
    ) -> std::result::Result<PreparedBatch, AttachmentIoError> {
        prepare_batch(&self.root, paths, clipboard_images)
            .await
            .map_err(anyhow::Error::into_boxed_dyn_error)
    }
}

async fn prepare_batch(
    root: &Path,
    paths: Vec<PathBuf>,
    clipboard_images: Vec<Arc<[u8]>>,
) -> Result<PreparedBatch> {
    let count = paths.len() + clipboard_images.len();
    ensure!(
        (1..=MAX_ATTACHMENTS).contains(&count),
        "Выберите от 1 до {MAX_ATTACHMENTS} файлов"
    );
    let mut unique = HashSet::with_capacity(paths.len());
    ensure!(
        paths.iter().all(|path| unique.insert(path)),
        "Один файл выбран несколько раз"
    );

    enum Source {
        File(PathBuf),
        Image(Arc<[u8]>),
    }
    let outgoing = root.join("Outgoing");
    let mut snapshots = Vec::with_capacity(count);
    let mut buffer = vec![0; COPY_BUFFER_BYTES];
    let sources = paths
        .into_iter()
        .map(Source::File)
        .chain(clipboard_images.into_iter().map(Source::Image));
    for source in sources {
        let prepared = match source {
            Source::File(path) => prepare_file(path, &outgoing, &mut buffer).await,
            Source::Image(image) => {
                prepare_snapshot(
                    CLIPBOARD_IMAGE_NAME.into(),
                    ready(Ok(image.as_ref())),
                    &outgoing,
                    &mut buffer,
                )
                .await
            }
        };
        match prepared {
            Ok(snapshot) => snapshots.push(snapshot),
            Err(error) => {
                // Only the new snapshots created by this batch are rolled back.
                for snapshot in snapshots {
                    let directory = outgoing.join(snapshot.attachment.id);
                    let _ = tokio::fs::remove_file(snapshot.path).await;
                    let _ = tokio::fs::remove_file(directory.join(DESCRIPTOR_NAME)).await;
                    let _ = tokio::fs::remove_dir(directory).await;
                }
                return Err(error.context("Сообщение с файлами не отправлено"));
            }
        }
    }
    let previews = preview_sources(&snapshots);
    let image_previews = if previews.is_empty() {
        ImagePreviews::new()
    } else {
        tokio::task::spawn_blocking(move || preview_images(previews))
            .await
            .unwrap_or_default()
    };
    Ok(PreparedBatch {
        snapshots,
        image_previews,
    })
}

async fn prepare_file(
    path: PathBuf,
    outgoing: &Path,
    buffer: &mut [u8],
) -> Result<PreparedAttachment> {
    let name = safe_name(
        path.file_name()
            .context("Не выбрано имя файла")?
            .to_string_lossy()
            .as_ref(),
    );
    prepare_snapshot(name, tokio::fs::File::open(path), outgoing, buffer).await
}

async fn prepare_snapshot<Source: AsyncRead + Unpin>(
    name: String,
    source: impl Future<Output = std::io::Result<Source>>,
    outgoing: &Path,
    buffer: &mut [u8],
) -> Result<PreparedAttachment> {
    let id = crate::random_id();
    tokio::fs::create_dir_all(outgoing).await?;
    let directory = outgoing.join(&id);
    tokio::fs::create_dir(&directory).await?;
    let path = directory.join(native_filename(name.clone()));
    let result = async {
        // The sender keeps these bytes when the original changes or is moved.
        let mut source = source.await?;
        let mut output = tokio::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .await?;
        let mut digest = Sha256::new();
        let mut size = 0;
        loop {
            let count = source.read(buffer).await?;
            if count == 0 {
                break;
            }
            output.write_all(&buffer[..count]).await?;
            digest.update(&buffer[..count]);
            size += count as u64;
        }
        output.sync_all().await?;
        let attachment = Attachment {
            id,
            name,
            size,
            sha256: format!("{:x}", digest.finalize()),
        };
        tokio::fs::write(
            directory.join(DESCRIPTOR_NAME),
            serde_json::to_vec(&attachment)?,
        )
        .await?;
        Ok::<_, anyhow::Error>(attachment)
    }
    .await;
    match result {
        Ok(attachment) => Ok(PreparedAttachment { attachment, path }),
        Err(error) => {
            let _ = tokio::fs::remove_dir_all(&directory).await;
            Err(error)
        }
    }
}

struct PreviewSource {
    id: String,
    path: PathBuf,
    size: u64,
    sha256: String,
}

fn preview_sources(snapshots: &[PreparedAttachment]) -> Vec<PreviewSource> {
    snapshots
        .iter()
        .filter(|snapshot| attachment_preview::is_supported_name(&snapshot.attachment.name))
        .take(MAX_PREVIEWS)
        .map(|snapshot| PreviewSource {
            id: snapshot.attachment.id.clone(),
            path: snapshot.path.clone(),
            size: snapshot.attachment.size,
            sha256: snapshot.attachment.sha256.clone(),
        })
        .collect()
}

fn preview_images(sources: Vec<PreviewSource>) -> ImagePreviews {
    sources
        .into_iter()
        .filter_map(|source| {
            let image = attachment_preview::load(&source.path, source.size, &source.sha256)?;
            let thumbnail = attachment_preview::encode_thumbnail(image)?;
            Some((source.id, STANDARD.encode(thumbnail)))
        })
        .collect()
}

#[cfg(feature = "test-support")]
pub(super) mod test_support {
    use super::*;
    use crate::attachments::outgoing_snapshot_name;
    use campfire_domain::chat::attachments::valid_metadata;

    pub async fn prepare(path: PathBuf, root: &Path) -> Result<PreparedAttachment> {
        prepare_file(
            path,
            &root.join("Outgoing"),
            &mut vec![0; COPY_BUFFER_BYTES],
        )
        .await
    }

    pub async fn restore(root: &Path) -> Result<Vec<PreparedAttachment>> {
        // A locally written descriptor stores a bounded filename, ID, size and SHA-256.
        const MAX_DESCRIPTOR_BYTES: usize = 4096;
        let mut entries = match tokio::fs::read_dir(root.join("Outgoing")).await {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error.into()),
        };
        let mut snapshots = Vec::new();
        while let Some(entry) = entries.next_entry().await? {
            let Ok(file) = tokio::fs::File::open(entry.path().join(DESCRIPTOR_NAME)).await else {
                continue;
            };
            let mut bytes = Vec::new();
            if file
                .take(MAX_DESCRIPTOR_BYTES as u64 + 1)
                .read_to_end(&mut bytes)
                .await
                .is_err()
                || bytes.len() > MAX_DESCRIPTOR_BYTES
            {
                continue;
            }
            let Ok(attachment) = serde_json::from_slice::<Attachment>(&bytes) else {
                continue;
            };
            if !valid_metadata(&attachment) || entry.file_name().to_string_lossy() != attachment.id
            {
                continue;
            }
            let path = entry
                .path()
                .join(native_filename(outgoing_snapshot_name(&attachment.name)));
            if path.is_file() {
                snapshots.push(PreparedAttachment { attachment, path });
            }
        }
        Ok(snapshots)
    }
}
