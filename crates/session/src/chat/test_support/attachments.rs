use crate::chat::ChatMessage;
use crate::chat::revisions::MessageOperation;
use campfire_domain::chat::attachments::{Attachment, MAX_ATTACHMENTS};
use std::path::Path;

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

pub fn legacy_single_files_and_grouped_history_keep_all_metadata(settings: &Path) {
    let mut legacy = message();
    legacy.attachment = Some(file(0));
    let json = serde_json::to_value(&legacy).unwrap();
    assert!(json.get("attachments").is_none());
    let restored: ChatMessage = serde_json::from_value(json).unwrap();
    assert_eq!(restored.files().count(), 1);
    assert!(restored.valid_files());
    let mut grouped = message();
    grouped.attachments = vec![file(1), file(2), file(3)];
    let root = settings.join("Diagnostics").join(format!(
        "batch-history-{}",
        campfire_infrastructure::random_id()
    ));
    std::fs::create_dir_all(&root).unwrap();
    let history = campfire_networking::history::new_storage(root);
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

pub fn caption_edits_keep_all_files_and_deletion_removes_the_whole_group() {
    let mut message = message();
    message.attachments = vec![file(0), file(1)];
    let edit = crate::chat::revisions::new_message_change(
        &message,
        "author",
        MessageOperation::Edit {
            text: String::new(),
        },
    )
    .unwrap();
    edit.apply_to("author", &mut message).unwrap();
    assert_eq!(message.files().count(), 2);
    let deletion =
        crate::chat::revisions::new_message_change(&message, "author", MessageOperation::Delete)
            .unwrap();
    deletion.apply_to("author", &mut message).unwrap();
    assert!(message.is_deleted());
    assert!(!message.has_files());
    assert!(message.validate_revision().is_ok());
    message.attachments.push(file(2));
    assert!(message.validate_revision().is_err());
}

pub fn grouped_metadata_rejects_duplicates_excess_and_invalid_digests() {
    let mut message = message();
    message.attachments = (0..MAX_ATTACHMENTS).map(file).collect();
    assert!(message.valid_files());
    let bytes = serde_json::to_vec(&message).unwrap();
    assert_eq!(
        serde_json::from_slice::<ChatMessage>(&bytes)
            .unwrap()
            .attachments
            .len(),
        MAX_ATTACHMENTS
    );
    message.attachments.push(file(MAX_ATTACHMENTS));
    assert!(serde_json::from_slice::<ChatMessage>(&serde_json::to_vec(&message).unwrap()).is_err());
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
