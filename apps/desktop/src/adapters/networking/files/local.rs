use crate::chat::image_previews::{ImagePreviews, MAX_PREVIEWS};
use crate::media::image_preview;
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use campfire_application::history::RoomHistory;
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use super::{Attachment, Registry, native_filename, outgoing_snapshot_name, safe_name, valid_id};
/// Locate a previously downloaded attachment without contacting its sender.
/// This restores the local open-file action; it does not revalidate the hash.
pub fn existing_download(root: &std::path::Path, attachment: &Attachment) -> Option<PathBuf> {
    existing_copy(
        &root.join("Received"),
        attachment,
        safe_name(&attachment.name),
    )
}

pub fn existing_outgoing(root: &std::path::Path, attachment: &Attachment) -> Option<PathBuf> {
    existing_copy(
        &root.join("Outgoing"),
        attachment,
        outgoing_snapshot_name(&attachment.name),
    )
}

pub(crate) fn prepare_image_previews(root: &Path, attachments: &[Attachment]) -> ImagePreviews {
    attachments
        .iter()
        .filter(|attachment| image_preview::is_supported_name(&attachment.name))
        .take(MAX_PREVIEWS)
        .filter_map(|attachment| {
            let path = existing_outgoing(root, attachment)?;
            let image = image_preview::load(&path, attachment.size, &attachment.sha256)?;
            let thumbnail = image_preview::encode_thumbnail(image)?;
            Some((attachment.id.clone(), STANDARD.encode(thumbnail)))
        })
        .collect()
}

#[derive(Default)]
pub(crate) struct PublishedSnapshots {
    pub(crate) files: HashMap<String, (Attachment, PathBuf)>,
    pub(crate) messages: HashMap<String, Vec<String>>,
}

pub(crate) fn published_snapshots(
    files: &Path,
    chats: PathBuf,
    room_id: &str,
    own_id: &str,
) -> Result<PublishedSnapshots> {
    let mut published = PublishedSnapshots::default();
    let history = crate::history::new_storage(chats);
    history
        .visit(room_id, &mut |record| {
            let message = record.message;
            if message.author == own_id && !message.is_deleted() {
                for attachment in message
                    .files()
                    .filter(|attachment| crate::chat::attachments::valid_metadata(attachment))
                {
                    if let Some(path) = existing_outgoing(files, attachment) {
                        published
                            .files
                            .insert(attachment.id.clone(), (attachment.clone(), path));
                        published
                            .messages
                            .entry(message.id.clone())
                            .or_default()
                            .push(attachment.id.clone());
                    }
                }
            }
        })
        .map_err(anyhow::Error::from_boxed)?;
    Ok(published)
}

fn existing_copy(
    directory: &std::path::Path,
    attachment: &Attachment,
    filename: String,
) -> Option<PathBuf> {
    if !valid_id(&attachment.id) {
        return None;
    }
    let path = directory
        .join(&attachment.id)
        .join(native_filename(filename));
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
        .join(native_filename(safe_name(&attachment.name)));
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
    prepare_snapshot(name, tokio::fs::File::open(path), root, registry).await
}

pub(super) async fn prepare_snapshot(
    name: String,
    source: impl std::future::Future<Output = std::io::Result<impl tokio::io::AsyncRead + Unpin>>,
    root: PathBuf,
    registry: Registry,
) -> Result<Attachment> {
    let id = crate::identifiers::random_id();
    let outgoing = root.join("Outgoing");
    tokio::fs::create_dir_all(&outgoing).await?;
    let directory = outgoing.join(&id);
    tokio::fs::create_dir(&directory).await?;
    let destination = directory.join(native_filename(name.clone()));
    let result = async {
        // Keep a private snapshot: the original can be changed or moved after sending.
        let mut source = source.await?;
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

#[cfg(test)]
pub async fn restore(root: &std::path::Path, registry: &Registry) -> Result<()> {
    // A locally written descriptor contains a bounded filename, ID, size and SHA-256.
    const MAX_DESCRIPTOR_BYTES: usize = 4096;
    let mut entries = match tokio::fs::read_dir(root.join("Outgoing")).await {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error.into()),
    };
    while let Some(entry) = entries.next_entry().await? {
        let Ok(file) = tokio::fs::File::open(entry.path().join("metadata.json")).await else {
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
        if !crate::chat::attachments::valid_metadata(&attachment)
            || entry.file_name().to_string_lossy() != attachment.id
        {
            continue;
        }
        let path = entry
            .path()
            .join(native_filename(outgoing_snapshot_name(&attachment.name)));
        if path.is_file() {
            registry
                .write()
                .await
                .insert(attachment.id.clone(), (attachment, path));
        }
    }
    Ok(())
}

#[cfg(test)]
mod scope_tests {
    use super::*;
    use crate::{chat::ChatMessage, history::new_storage};

    #[tokio::test]
    async fn restores_only_the_rooms_own_published_attachments() {
        let root = crate::storage::test_fixture_root()
            .join(format!("file-scope-{}", crate::identifiers::random_id()));
        let chats = root.join("Chats");
        let files = root.join("Files");
        tokio::fs::create_dir_all(&chats).await.unwrap();
        let source = root.join("source.txt");
        tokio::fs::write(&source, b"test").await.unwrap();
        let staged = Registry::default();
        let first = prepare(source.clone(), files.clone(), staged.clone())
            .await
            .unwrap();
        let second = prepare(source.clone(), files.clone(), staged.clone())
            .await
            .unwrap();
        let unsent = prepare(source, files.clone(), staged).await.unwrap();
        let first_room = "a".repeat(64);
        let second_room = "b".repeat(64);
        let own = iroh::SecretKey::generate().public().to_string();
        let other = iroh::SecretKey::generate().public().to_string();
        let history = new_storage(chats.clone());
        let message = |author: &str, attachment: Attachment| ChatMessage {
            channel: Default::default(),
            id: crate::identifiers::random_id(),
            author: author.into(),
            name: "Тест".into(),
            text: String::new(),
            timestamp: 1,
            revision: None,
            attachment: Some(attachment),
            attachments: vec![],
            image_previews: Default::default(),
            media: None,
            reply_to: None,
        };
        history
            .append(&first_room, &message(&own, first.clone()), 1)
            .unwrap();
        history
            .append(&second_room, &message(&own, second.clone()), 1)
            .unwrap();
        history
            .append(&first_room, &message(&other, unsent.clone()), 1)
            .unwrap();
        let restored = published_snapshots(&files, chats.clone(), &first_room, &own)
            .unwrap()
            .files;
        assert!(restored.contains_key(&first.id));
        assert!(!restored.contains_key(&second.id));
        assert!(!restored.contains_key(&unsent.id));
        assert_eq!(restored.len(), 1);
        let restored = published_snapshots(&files, chats, &second_room, &own)
            .unwrap()
            .files;
        assert_eq!(restored.keys().collect::<Vec<_>>(), [&second.id]);
    }
}
