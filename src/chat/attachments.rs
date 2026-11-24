use crate::networking::{files::Attachment, room::ChatMessage};
use serde::Deserialize;

pub(crate) const MAX_ATTACHMENTS: usize = 32;

pub(crate) fn valid_metadata(attachment: &Attachment) -> bool {
    crate::networking::files::valid_id(&attachment.id)
        && !attachment.name.is_empty()
        && attachment.name.len() < 1024
        && attachment.sha256.len() == 64
        && attachment
            .sha256
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit())
}

pub(crate) fn read_attachments<'de, Deserializer: serde::Deserializer<'de>>(
    deserializer: Deserializer,
) -> Result<Vec<Attachment>, Deserializer::Error> {
    let attachments = Vec::<Attachment>::deserialize(deserializer)?;
    let mut identifiers = std::collections::HashSet::new();
    if attachments.len() > MAX_ATTACHMENTS
        || attachments
            .iter()
            .any(|attachment| !valid_metadata(attachment) || !identifiers.insert(&attachment.id))
    {
        return Err(serde::de::Error::custom("Некорректный список вложений"));
    }
    Ok(attachments)
}

impl ChatMessage {
    pub(crate) fn files(&self) -> impl Iterator<Item = &Attachment> {
        self.attachment.iter().chain(self.attachments.iter())
    }

    pub(crate) fn has_files(&self) -> bool {
        self.attachment.is_some() || !self.attachments.is_empty()
    }

    pub(crate) fn valid_files(&self) -> bool {
        let mut identifiers = std::collections::HashSet::new();
        self.files().count() <= MAX_ATTACHMENTS
            && self
                .files()
                .all(|attachment| valid_metadata(attachment) && identifiers.insert(&attachment.id))
    }

    pub(crate) fn file_names(&self) -> String {
        self.files()
            .map(|file| file.name.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chat::revisions::{MessageChange, MessageOperation};

    fn file(index: usize) -> Attachment {
        Attachment {
            id: format!("file-{index}"),
            name: format!("Вложение-{index}.txt"),
            size: index as u64,
            sha256: "a".repeat(64),
        }
    }

    fn message() -> ChatMessage {
        serde_json::from_value(serde_json::json!({"id":"message", "author":"author", "name":"Друг", "text":"Подпись", "timestamp":1})).unwrap()
    }

    #[test]
    fn legacy_single_files_and_grouped_history_keep_all_metadata() {
        let mut legacy = message();
        legacy.attachment = Some(file(0));
        let json = serde_json::to_value(&legacy).unwrap();
        assert!(json.get("attachments").is_none());
        let restored: ChatMessage = serde_json::from_value(json).unwrap();
        assert_eq!(restored.files().count(), 1);
        assert!(restored.valid_files());
        let mut grouped = message();
        grouped.attachments = vec![file(1), file(2), file(3)];
        let root = crate::storage::DataPaths::initialize()
            .unwrap()
            .settings
            .join("Diagnostics")
            .join(format!(
                "batch-history-{}",
                crate::networking::room::random_id()
            ));
        std::fs::create_dir_all(&root).unwrap();
        let history = crate::history::HistoryStorage::new(root);
        let room = "b".repeat(64);
        history.append(&room, &legacy, 10).unwrap();
        grouped.id = "group".into();
        history.append(&room, &grouped, 11).unwrap();
        let records = history.load(&room).unwrap();
        assert_eq!(records.len(), 2);
        assert_eq!(records[0].message.files().count(), 1);
        assert_eq!(records[1].message.attachments, grouped.attachments);
        assert!(records[1].message.file_names().contains("Вложение-3.txt"));
        assert_eq!(records[1].message.text, "Подпись");
    }

    #[test]
    fn caption_edits_keep_all_files_and_deletion_removes_the_whole_group() {
        let mut message = message();
        message.attachments = vec![file(0), file(1)];
        message.image_previews.insert(file(1).id, "dGVzdA==".into());
        let edit = MessageChange::new(
            &message,
            "author",
            MessageOperation::Edit {
                text: String::new(),
            },
        )
        .unwrap();
        edit.apply_to("author", &mut message).unwrap();
        assert_eq!(message.files().count(), 2);
        assert_eq!(message.image_previews.len(), 1);
        let deletion = MessageChange::new(&message, "author", MessageOperation::Delete).unwrap();
        deletion.apply_to("author", &mut message).unwrap();
        assert!(message.is_deleted());
        assert!(!message.has_files());
        assert!(message.image_previews.is_empty());
        assert!(message.validate_revision().is_ok());
        message.attachments.push(file(2));
        assert!(message.validate_revision().is_err());
    }

    #[test]
    fn grouped_metadata_rejects_duplicates_excess_and_invalid_digests() {
        let mut message = message();
        message.attachments = (0..MAX_ATTACHMENTS).map(file).collect();
        assert!(message.valid_files());
        message.attachments.push(file(MAX_ATTACHMENTS));
        assert!(!message.valid_files());
        assert!(
            serde_json::from_value::<ChatMessage>(serde_json::to_value(&message).unwrap()).is_err()
        );
        message.attachments = vec![file(0), file(0)];
        assert!(
            serde_json::from_value::<ChatMessage>(serde_json::to_value(&message).unwrap()).is_err()
        );
        message.attachments = vec![file(0)];
        message.attachment = Some(file(0));
        assert!(!message.valid_files());
        message.attachment = None;
        message.attachments[0].sha256 = "x".repeat(64);
        assert!(
            serde_json::from_value::<ChatMessage>(serde_json::to_value(&message).unwrap()).is_err()
        );
    }
}
