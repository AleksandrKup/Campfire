//! Recover uploads from this room's own published messages.

use crate::chat::replies::ReplyReference;
use anyhow::Result;
use campfire_application::{chat::attachment_storage::LocalCopies, history::RoomHistory};
use campfire_domain::chat::attachments::{Attachment, valid_metadata};
use campfire_infrastructure::history::rooms::HistoryRecord;
use std::{collections::HashMap, path::PathBuf};

#[derive(Default)]
pub(crate) struct PublishedSnapshots {
    pub(crate) files: HashMap<String, (Attachment, PathBuf)>,
    pub(crate) messages: HashMap<String, Vec<String>>,
}

pub(crate) fn published_snapshots(
    copies: &impl LocalCopies,
    history: &(impl RoomHistory<Record = HistoryRecord<ReplyReference>> + ?Sized),
    room_id: &str,
    own_id: &str,
) -> Result<PublishedSnapshots> {
    let mut published = PublishedSnapshots::default();
    history
        .visit(room_id, &mut |record| {
            let message = record.message;
            if message.author == own_id && !message.is_deleted() {
                for attachment in message
                    .files()
                    .filter(|attachment| valid_metadata(attachment))
                {
                    if let Some(path) = copies.existing_outgoing(attachment) {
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

#[cfg(feature = "test-support")]
pub(crate) mod scope_tests {
    use super::*;
    use crate::files::{Registry, prepare};
    use crate::{chat::ChatMessage, history::new_storage};
    use campfire_infrastructure::attachments::LocalAttachments;

    pub(crate) async fn restores_only_the_rooms_own_published_attachments() {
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
        let history = new_storage(chats);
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
        let copies = LocalAttachments::new(files);
        let restored = published_snapshots(&copies, &history, &first_room, &own)
            .unwrap()
            .files;
        assert!(restored.contains_key(&first.id));
        assert!(!restored.contains_key(&second.id));
        assert!(!restored.contains_key(&unsent.id));
        assert_eq!(restored.len(), 1);
        let restored = published_snapshots(&copies, &history, &second_room, &own)
            .unwrap()
            .files;
        assert_eq!(restored.keys().collect::<Vec<_>>(), [&second.id]);
    }
}
