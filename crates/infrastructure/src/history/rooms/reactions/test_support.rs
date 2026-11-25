use super::*;
use campfire_domain::chat::reactions::ReactionEmoji;
use std::{collections::HashSet, path::Path};

fn identity(byte: u8) -> String {
    format!("participant-{byte}")
}
fn valid_author(author: &str) -> bool {
    author
        .strip_prefix("participant-")
        .is_some_and(|id| id.parse::<u8>().is_ok())
}

fn fixture(fixtures: &Path) -> (HistoryStorage<serde_json::Value>, String, ReactionChange) {
    let directory = fixtures.join(format!("reaction-test-{}", crate::random_id()));
    fs::create_dir_all(&directory).unwrap();
    let target =
        serde_json::from_value(serde_json::json!({"author":identity(1),"id":"same-message-id"}))
            .unwrap();
    (
        HistoryStorage::new(directory, valid_author),
        "a".repeat(64),
        ReactionChange {
            target,
            emoji: ReactionEmoji::Fire,
            enabled: true,
        },
    )
}

pub fn reload_preserves_actor_sets_removals_and_author_scoped_message_ids(fixtures: &Path) {
    let (storage, room, mut change) = fixture(fixtures);
    storage
        .append_reaction(&room, &identity(2), &change, 100)
        .unwrap();
    storage
        .append_reaction(&room, &identity(2), &change, 101)
        .unwrap();
    storage
        .append_reaction(&room, &identity(3), &change, 102)
        .unwrap();
    let other_target =
        serde_json::from_value(serde_json::json!({"author":identity(4),"id":"same-message-id"}))
            .unwrap();
    let other = ReactionChange {
        target: other_target,
        ..change.clone()
    };
    storage
        .append_reaction(&room, &identity(2), &other, 103)
        .unwrap();
    change.enabled = false;
    storage
        .append_reaction(&room, &identity(2), &change, 104)
        .unwrap();
    let known = HashSet::from([change.target.clone(), other.target.clone()]);
    let loaded = storage
        .load_reactions_matching(&room, |key| known.contains(key))
        .unwrap();
    assert_eq!(loaded.skipped_records, 0);
    assert_eq!(
        loaded.book.actors(&change.target, change.emoji).unwrap(),
        &HashSet::from([identity(3)])
    );
    assert!(
        loaded
            .book
            .contains(&other.target, other.emoji, &identity(2))
    );
    assert!(
        storage
            .load_reactions_matching(&room, |_| false)
            .unwrap()
            .book
            .actors(&change.target, change.emoji)
            .is_none()
    );
}

pub fn unknown_schema_is_read_only_and_corrupt_tail_does_not_swallow_new_events(fixtures: &Path) {
    let (storage, room, change) = fixture(fixtures);
    storage
        .append_reaction(&room, &identity(2), &change, 100)
        .unwrap();
    let path = storage
        .directory
        .join("Reactions")
        .join(format!("{room}.jsonl"));
    OpenOptions::new()
        .append(true)
        .open(&path)
        .unwrap()
        .write_all(b"interrupted")
        .unwrap();
    storage
        .append_reaction(&room, &identity(3), &change, 101)
        .unwrap();
    let known = HashSet::from([change.target.clone()]);
    let loaded = storage
        .load_reactions_matching(&room, |key| known.contains(key))
        .unwrap();
    assert_eq!(loaded.skipped_records, 1);
    assert_eq!(
        loaded
            .book
            .actors(&change.target, change.emoji)
            .unwrap()
            .len(),
        2
    );
    OpenOptions::new()
        .append(true)
        .open(&path)
        .unwrap()
        .write_all(b"{\"schema_version\":2,\"future\":true}\n")
        .unwrap();
    let before = fs::read(&path).unwrap();
    assert!(
        storage
            .load_reactions_matching(&room, |key| known.contains(key))
            .is_err()
    );
    assert_eq!(fs::read(&path).unwrap(), before);
}

pub fn retention_preserves_new_events_unknown_records_and_cancellation(fixtures: &Path) {
    let (storage, room, change) = fixture(fixtures);
    storage
        .append_reaction(&room, &identity(2), &change, 10)
        .unwrap();
    storage
        .append_reaction(&room, &identity(3), &change, 100)
        .unwrap();
    let path = storage
        .directory
        .join("Reactions")
        .join(format!("{room}.jsonl"));
    let unknown = b"{\"schema_version\":9,\"received_at\":1}\n";
    OpenOptions::new()
        .append(true)
        .open(&path)
        .unwrap()
        .write_all(unknown)
        .unwrap();
    let before = fs::read(&path).unwrap();
    assert!(
        storage
            .prune_reactions(&room, 50, &AtomicBool::new(true))
            .is_err()
    );
    assert_eq!(fs::read(&path).unwrap(), before);
    assert!(matches!(
        storage
            .prune_reactions(&room, 50, &AtomicBool::new(false))
            .unwrap(),
        super::super::rewrite::RewriteKind::Committed
    ));
    let bytes = fs::read(&path).unwrap();
    assert!(bytes.ends_with(unknown));
    let records: Vec<SavedReaction> = bytes
        .split(|byte| *byte == b'\n')
        .filter_map(|line| serde_json::from_slice(line).ok())
        .collect();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].actor, identity(3));
    assert_eq!(records[0].received_at, 100);
}

pub fn invalid_room_does_not_create_a_reaction_directory(fixtures: &Path) {
    let (storage, _, change) = fixture(fixtures);
    assert!(
        storage
            .append_reaction("../escape", &identity(2), &change, 100)
            .is_err()
    );
    assert!(!storage.directory.join("Reactions").exists());
    assert!(
        storage
            .load_reactions_matching("../escape", |_| false)
            .is_err()
    );
}
