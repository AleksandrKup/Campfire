//! Locate and verify copies stored under the portable attachment directory.

use super::{LocalAttachments, native_filename, outgoing_snapshot_name, safe_name};
use anyhow::{Context, ensure};
use campfire_application::chat::attachment_storage::{AttachmentIoError, LocalCopies};
use campfire_domain::chat::{attachments::Attachment, valid_id};
use sha2::{Digest, Sha256};
use std::path::PathBuf;
use tokio::io::AsyncReadExt;

impl LocalCopies for LocalAttachments {
    fn existing_download(&self, attachment: &Attachment) -> Option<PathBuf> {
        self.existing_copy("Received", attachment, safe_name(&attachment.name))
    }

    fn existing_outgoing(&self, attachment: &Attachment) -> Option<PathBuf> {
        self.existing_copy(
            "Outgoing",
            attachment,
            outgoing_snapshot_name(&attachment.name),
        )
    }

    async fn verify_download(&self, attachment: &Attachment) -> Result<(), AttachmentIoError> {
        self.verify_received(attachment)
            .await
            .map_err(anyhow::Error::into_boxed_dyn_error)
    }
}

impl LocalAttachments {
    fn copy_path(&self, directory: &str, id: &str, filename: String) -> PathBuf {
        self.root
            .join(directory)
            .join(id)
            .join(native_filename(filename))
    }

    fn existing_copy(
        &self,
        directory: &str,
        attachment: &Attachment,
        filename: String,
    ) -> Option<PathBuf> {
        if !valid_id(&attachment.id) {
            return None;
        }
        let path = self.copy_path(directory, &attachment.id, filename);
        let metadata = std::fs::metadata(&path).ok()?;
        (metadata.is_file() && metadata.len() == attachment.size).then_some(path)
    }

    async fn verify_received(&self, attachment: &Attachment) -> anyhow::Result<()> {
        ensure!(valid_id(&attachment.id), "Некорректный ID файла");
        ensure!(
            attachment.sha256.len() == 64
                && attachment
                    .sha256
                    .bytes()
                    .all(|byte| byte.is_ascii_hexdigit()),
            "Некорректная контрольная сумма"
        );
        let path = self.copy_path("Received", &attachment.id, safe_name(&attachment.name));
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
}
