use crate::chat::MAX_CHAT_MESSAGE_BYTES;
use crate::chat::{ChatMessage, revisions::MessageOperation};
use campfire_domain::chat::revisions::MessageRevision;

fn message() -> ChatMessage {
    serde_json::from_value(serde_json::json!({
        "id":"shared-id", "author":"original-author", "name":"Друг", "text":"Исходный текст", "timestamp":100
    })).unwrap()
}

pub fn edits_are_author_scoped_ordered_and_do_not_rewrite_the_original_send_time() {
    let original = message();
    let author = original.author.clone();
    let first = crate::chat::revisions::new_message_change(
        &original,
        &author,
        MessageOperation::Edit {
            text: "Первая правка".into(),
        },
    )
    .unwrap();
    let mut second_source = original.clone();
    first.apply_to(&author, &mut second_source).unwrap();
    let second = crate::chat::revisions::new_message_change(
        &second_source,
        &author,
        MessageOperation::Edit {
            text: "Вторая правка".into(),
        },
    )
    .unwrap();
    let mut receiver = original.clone();
    assert!(second.apply_to(&author, &mut receiver).unwrap());
    assert!(!first.apply_to(&author, &mut receiver).unwrap());
    assert!(!second.apply_to(&author, &mut receiver).unwrap());
    assert_eq!(receiver.text, "Вторая правка");
    assert_eq!(receiver.timestamp, original.timestamp);
    assert_eq!(receiver.name, original.name);
    assert!(second.apply_to("different-author", &mut receiver).is_err());
    assert_eq!(receiver.text, "Вторая правка");
    assert!(
        crate::chat::revisions::new_message_change(
            &original,
            "different-author",
            MessageOperation::Delete
        )
        .is_err()
    );
}

pub fn deletion_wins_over_out_of_order_edits_and_old_replay_snapshots() {
    let mut original = message();
    original.attachment = Some(crate::chat::attachments::Attachment {
        id: "file".into(),
        name: "test.txt".into(),
        size: 1,
        sha256: "0".repeat(64),
    });
    original.reply_to = Some(crate::chat::replies::ReplyReference::new(
        &"a".repeat(64),
        "original",
    ));
    original.media = Some(campfire_networking::chat::media::sample_sticker());
    let author = original.author.clone();
    let delete =
        crate::chat::revisions::new_message_change(&original, &author, MessageOperation::Delete)
            .unwrap();
    let mut later_edit = crate::chat::revisions::new_message_change(
        &original,
        &author,
        MessageOperation::Edit {
            text: "Опоздавшая правка".into(),
        },
    )
    .unwrap();
    later_edit.version.counter = 2;
    for edit_first in [false, true] {
        let mut receiver = original.clone();
        if edit_first {
            later_edit.apply_to(&author, &mut receiver).unwrap();
        }
        assert!(delete.apply_to(&author, &mut receiver).unwrap());
        assert!(!later_edit.apply_to(&author, &mut receiver).unwrap());
        assert!(!receiver.merge_revision(&original).unwrap());
        assert!(receiver.is_deleted());
        assert!(
            receiver.text.is_empty()
                && receiver.attachment.is_none()
                && receiver.media.is_none()
                && receiver.reply_to.is_none()
        );
        receiver.validate_revision().unwrap();
        assert!(
            crate::chat::revisions::new_message_change(
                &receiver,
                &author,
                MessageOperation::Edit {
                    text: "Вернуть".into()
                }
            )
            .is_err()
        );
    }
}

pub fn simultaneous_revisions_converge_and_invalid_or_exhausted_versions_are_rejected() {
    let original = message();
    let author = original.author.clone();
    assert!(
        crate::chat::revisions::new_message_change(
            &original,
            &author,
            MessageOperation::Edit {
                text: "Ж".repeat(MAX_CHAT_MESSAGE_BYTES)
            }
        )
        .is_err()
    );
    let empty = crate::chat::revisions::new_message_change(
        &original,
        &author,
        MessageOperation::Edit {
            text: String::new(),
        },
    )
    .unwrap();
    let mut unchanged = original.clone();
    assert!(empty.apply_to(&author, &mut unchanged).is_err());
    assert_eq!(unchanged.text, original.text);
    let mut first = crate::chat::revisions::new_message_change(
        &original,
        &author,
        MessageOperation::Edit {
            text: "Первый".into(),
        },
    )
    .unwrap();
    first.version.nonce = "a".repeat(32);
    let mut second = first.clone();
    second.version.nonce = "b".repeat(32);
    second.operation = MessageOperation::Edit {
        text: "Второй".into(),
    };
    for order in [[&first, &second], [&second, &first]] {
        let mut receiver = original.clone();
        for change in order {
            change.apply_to(&author, &mut receiver).unwrap();
        }
        assert_eq!(receiver.text, "Второй");
    }
    let mut invalid = first.clone();
    invalid.version.counter = 0;
    assert!(invalid.validate().is_err());
    invalid.version.counter = 1;
    invalid.version.nonce = "invalid".into();
    assert!(invalid.validate().is_err());
    first.version.counter = u64::MAX;
    let mut exhausted = original.clone();
    first.apply_to(&author, &mut exhausted).unwrap();
    assert!(
        crate::chat::revisions::new_message_change(&exhausted, &author, MessageOperation::Delete)
            .is_err()
    );
    let mut deleted = original;
    deleted.revision = Some(MessageRevision {
        schema_version: 1,
        version: second.version,
        changed_at: 0,
        deleted: true,
    });
    assert!(deleted.validate_revision().is_err());
}
