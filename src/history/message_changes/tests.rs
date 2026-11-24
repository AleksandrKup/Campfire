use super::*;
use crate::chat::revisions::MessageOperation;
use std::{fs, path::PathBuf};

#[test]
fn grouped_caption_edits_and_deletion_survive_a_history_rewrite() {
    let root = crate::storage::DataPaths::initialize()
        .unwrap()
        .settings
        .join("Diagnostics")
        .join(format!(
            "grouped-revisions-{}",
            crate::networking::room::random_id()
        ));
    fs::create_dir_all(&root).unwrap();
    let storage = HistoryStorage::new(root.clone());
    let room = "d".repeat(64);
    let path = root.join(format!("{room}.jsonl"));
    let mut original = message("author", "group", "Подпись");
    original.attachments = (0..2)
        .map(|index| crate::networking::files::Attachment {
            id: format!("file-{index}"),
            name: format!("Файл-{index}.png"),
            size: 0,
            sha256: "a".repeat(64),
        })
        .collect();
    original
        .image_previews
        .insert("file-0".into(), "dGVzdA==".into());
    storage.append(&room, &original, 12).unwrap();
    let mut record: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    record["future_field"] = serde_json::json!({"preserve":true});
    let mut bytes = serde_json::to_vec(&record).unwrap();
    bytes.push(b'\n');
    fs::write(&path, bytes).unwrap();
    let edit = MessageChange::new(
        &original,
        "author",
        MessageOperation::Edit {
            text: String::new(),
        },
    )
    .unwrap();
    let cancelled = AtomicBool::new(false);
    let edited = save_change(&storage, &room, "author", &edit, &cancelled, || {}, || {}).unwrap();
    let loaded = storage.load(&room).unwrap();
    assert_eq!(loaded[0].message.attachments, original.attachments);
    assert_eq!(loaded[0].message.image_previews, original.image_previews);
    assert!(loaded[0].message.text.is_empty());
    let deletion = MessageChange::new(&edited, "author", MessageOperation::Delete).unwrap();
    save_change(
        &storage,
        &room,
        "author",
        &deletion,
        &cancelled,
        || {},
        || {},
    )
    .unwrap();
    let raw: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert!(
        raw.get("attachments").is_none(),
        "Deleted record kept grouped attachment metadata"
    );
    assert!(raw.get("image_previews").is_none());
    assert_eq!(raw["future_field"]["preserve"], true);
    let loaded = storage.load(&room).unwrap();
    assert_eq!(loaded.len(), 1);
    assert!(loaded[0].message.is_deleted() && !loaded[0].message.has_files());
    assert!(loaded[0].message.validate_revision().is_ok());
    assert_eq!(loaded[0].received_at(), 12);
}

struct Fixture {
    root: PathBuf,
    storage: HistoryStorage,
    room: String,
}
impl Fixture {
    fn new() -> Self {
        let root = crate::storage::test_fixture_root().join(format!(
            "message-changes-{}",
            crate::networking::room::random_id()
        ));
        fs::create_dir_all(root.join("Chats")).unwrap();
        Self {
            storage: HistoryStorage::new(root.join("Chats")),
            root,
            room: "a".repeat(64),
        }
    }
    fn path(&self) -> PathBuf {
        self.storage.room_path(&self.room).unwrap()
    }
    fn assert_clean(&self) {
        assert!(
            !fs::read_dir(self.root.join("Chats"))
                .unwrap()
                .flatten()
                .any(|entry| entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with(".history-rewrite-"))
        );
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        assert!(self.root.starts_with(crate::storage::test_fixture_root()));
        fs::remove_dir_all(&self.root).unwrap();
    }
}
fn message(author: &str, id: &str, text: &str) -> ChatMessage {
    serde_json::from_value(
        serde_json::json!({"id":id,"author":author,"name":"Друг","text":text,"timestamp":100}),
    )
    .unwrap()
}

#[test]
fn an_incoming_deletion_retries_rewrite_or_append_conflicts_without_changing_its_version() {
    use std::io::Write;
    for append_conflict in [false, true] {
        let fixture = Fixture::new();
        let original = message("remote-author", "message", "Удаляемое тело");
        fixture
            .storage
            .append(&fixture.room, &original, 10)
            .unwrap();
        fixture
            .storage
            .append(&fixture.room, &message("other", "prune", "Очистка"), 0)
            .unwrap();
        let deletion =
            MessageChange::new(&original, &original.author, MessageOperation::Delete).unwrap();
        let cancelled = AtomicBool::new(false);
        let mut attempts = 0;
        let saved = save_with_retry(&cancelled, || {
            attempts += 1;
            save_change(
                &fixture.storage,
                &fixture.room,
                &original.author,
                &deletion,
                &cancelled,
                || {
                    if attempts != 1 {
                        return;
                    }
                    if append_conflict {
                        let mut file = fs::OpenOptions::new()
                            .append(true)
                            .open(fixture.path())
                            .unwrap();
                        file.write_all(&vec![b'x'; 1024 * 1024 + 1]).unwrap();
                        file.write_all(b"\n").unwrap();
                    } else {
                        let result = rewrite_room(
                            &fixture.storage,
                            &fixture.room,
                            &cancelled,
                            |bytes| {
                                let value: serde_json::Value = serde_json::from_slice(bytes)?;
                                Ok(if value["id"] == "prune" {
                                    RecordChange::Remove
                                } else {
                                    RecordChange::Keep
                                })
                            },
                            || {},
                            || {},
                        )
                        .unwrap();
                        assert!(matches!(result.kind, RewriteKind::Committed));
                    }
                },
                || {},
            )
        })
        .unwrap();
        assert_eq!(attempts, 2);
        assert!(saved.is_deleted());
        assert_eq!(saved.revision.as_ref().unwrap().version, deletion.version);
        let restored = fixture.storage.load(&fixture.room).unwrap();
        let restored = restored
            .iter()
            .find(|record| record.message.id == original.id)
            .unwrap();
        assert!(restored.message.is_deleted());
        assert_eq!(
            restored.message.revision.as_ref().unwrap().version,
            deletion.version
        );
        assert!(
            !fs::read_to_string(fixture.path())
                .unwrap()
                .contains("Удаляемое тело")
        );
        fixture.assert_clean();
    }
}

#[test]
fn permanent_save_errors_do_not_retry_and_a_busy_wait_can_be_cancelled() {
    let mut attempts = 0;
    assert!(
        save_with_retry(&AtomicBool::new(false), || {
            attempts += 1;
            anyhow::bail!("injected permanent write failure")
        })
        .is_err()
    );
    assert_eq!(attempts, 1);
    let cancelled = Arc::new(AtomicBool::new(false));
    let stopping = cancelled.clone();
    let (started, ready) = mpsc::channel();
    let worker = std::thread::spawn(move || {
        save_with_retry(&stopping, || {
            let _ = started.send(());
            Err(HistoryBusy.into())
        })
    });
    ready
        .recv_timeout(std::time::Duration::from_secs(2))
        .unwrap();
    cancelled.store(true, Ordering::Relaxed);
    worker.thread().unpark();
    assert!(worker.join().unwrap().is_err());
}

#[test]
fn edits_preserve_other_authors_receipts_unknown_fields_and_concurrent_appends() {
    let fixture = Fixture::new();
    let original = message("first-author", "same-id", "Исходный текст");
    fixture
        .storage
        .append(&fixture.room, &original, 10)
        .unwrap();
    let mut value: serde_json::Value =
        serde_json::from_slice(&fs::read(fixture.path()).unwrap()).unwrap();
    value["future_field"] = serde_json::json!({"preserve":true});
    let mut bytes = serde_json::to_vec(&value).unwrap();
    bytes.push(b'\n');
    fs::write(fixture.path(), bytes).unwrap();
    fixture
        .storage
        .append(
            &fixture.room,
            &message("second-author", "same-id", "Незатронуто"),
            20,
        )
        .unwrap();
    let edit = MessageChange::new(
        &original,
        &original.author,
        MessageOperation::Edit {
            text: "Новая версия".into(),
        },
    )
    .unwrap();
    let saved = save_change(
        &fixture.storage,
        &fixture.room,
        &original.author,
        &edit,
        &AtomicBool::new(false),
        || {
            fixture
                .storage
                .append(&fixture.room, &message("third-author", "tail", "Хвост"), 30)
                .unwrap();
        },
        || {},
    )
    .unwrap();
    assert_eq!(saved.text, "Новая версия");
    let loaded = fixture.storage.load(&fixture.room).unwrap();
    assert_eq!(loaded.len(), 3);
    assert_eq!(loaded[0].received_at(), 10);
    assert_eq!(loaded[0].message.timestamp, 100);
    assert_eq!(loaded[1].message.text, "Незатронуто");
    assert_eq!(loaded[2].message.text, "Хвост");
    let contents = fs::read_to_string(fixture.path()).unwrap();
    let first: serde_json::Value = serde_json::from_str(contents.lines().next().unwrap()).unwrap();
    assert_eq!(first["future_field"]["preserve"], true);
    let deletion = MessageChange::new(&saved, &saved.author, MessageOperation::Delete).unwrap();
    save_change(
        &fixture.storage,
        &fixture.room,
        &saved.author,
        &deletion,
        &AtomicBool::new(false),
        || {},
        || {},
    )
    .unwrap();
    let contents = fs::read_to_string(fixture.path()).unwrap();
    assert!(!contents.contains("Исходный текст") && !contents.contains("Новая версия"));
    assert!(
        fixture.storage.load(&fixture.room).unwrap()[0]
            .message
            .is_deleted()
    );
    fixture.assert_clean();
}

#[test]
fn another_rewrite_and_cancellation_cannot_commit_a_stale_edit() {
    let fixture = Fixture::new();
    let original = message("author", "message", "Исходный");
    fixture.storage.append(&fixture.room, &original, 1).unwrap();
    let edit = MessageChange::new(
        &original,
        &original.author,
        MessageOperation::Edit {
            text: "Первая".into(),
        },
    )
    .unwrap();
    let mut updated = original.clone();
    edit.apply_to(&original.author, &mut updated).unwrap();
    let later = MessageChange::new(
        &updated,
        &updated.author,
        MessageOperation::Edit {
            text: "Новая".into(),
        },
    )
    .unwrap();
    assert!(
        save_change(
            &fixture.storage,
            &fixture.room,
            &original.author,
            &edit,
            &AtomicBool::new(false),
            || {
                save_change(
                    &fixture.storage,
                    &fixture.room,
                    &original.author,
                    &later,
                    &AtomicBool::new(false),
                    || {},
                    || {},
                )
                .unwrap();
            },
            || {}
        )
        .is_err()
    );
    let unchanged = save_change(
        &fixture.storage,
        &fixture.room,
        &original.author,
        &edit,
        &AtomicBool::new(false),
        || {},
        || {},
    )
    .unwrap();
    assert_eq!(unchanged.text, "Новая");
    for late_cancel in [false, true] {
        let before = fs::read(fixture.path()).unwrap();
        let cancelled = AtomicBool::new(false);
        let deletion =
            MessageChange::new(&unchanged, &unchanged.author, MessageOperation::Delete).unwrap();
        assert!(
            save_change(
                &fixture.storage,
                &fixture.room,
                &original.author,
                &deletion,
                &cancelled,
                || {
                    if !late_cancel {
                        cancelled.store(true, Ordering::Relaxed);
                    }
                },
                || {
                    if late_cancel {
                        cancelled.store(true, Ordering::Relaxed);
                    }
                }
            )
            .is_err()
        );
        assert_eq!(fs::read(fixture.path()).unwrap(), before);
        fixture.assert_clean();
    }
}

#[test]
fn future_revision_records_survive_edit_attempts_and_retention_cleanup() {
    let fixture = Fixture::new();
    let original = message("author", "future", "Неизвестная версия");
    fixture.storage.append(&fixture.room, &original, 0).unwrap();
    let mut value: serde_json::Value =
        serde_json::from_slice(&fs::read(fixture.path()).unwrap()).unwrap();
    value["revision"] = serde_json::json!({"schema_version":2,"version":{"counter":1,"nonce":"a".repeat(32)},"changed_at":0,"deleted":false});
    let mut bytes = serde_json::to_vec(&value).unwrap();
    bytes.push(b'\n');
    fs::write(fixture.path(), &bytes).unwrap();
    let edit = MessageChange::new(&original, &original.author, MessageOperation::Delete).unwrap();
    assert!(
        save_change(
            &fixture.storage,
            &fixture.room,
            &original.author,
            &edit,
            &AtomicBool::new(false),
            || {},
            || {}
        )
        .is_err()
    );
    assert_eq!(fs::read(fixture.path()).unwrap(), bytes);
    fixture
        .storage
        .append(&fixture.room, &message("author", "old", "Старое"), 0)
        .unwrap();
    let job = crate::history::retention::CleanupJob::start(
        fixture.storage.clone(),
        crate::history::retention::RetentionPeriod::SevenDays,
        None,
    )
    .unwrap();
    let started = std::time::Instant::now();
    loop {
        assert!(started.elapsed() < std::time::Duration::from_secs(5));
        match job.poll().unwrap() {
            Some(crate::history::retention::CleanupEvent::Finished(summary)) => {
                assert_eq!(summary.removed_messages, 1);
                break;
            }
            Some(crate::history::retention::CleanupEvent::Failed(error)) => panic!("{error}"),
            _ => std::thread::sleep(std::time::Duration::from_millis(5)),
        }
    }
    drop(job);
    assert_eq!(fs::read(fixture.path()).unwrap(), bytes);
    fixture.assert_clean();
}

#[test]
#[cfg(windows)]
fn a_busy_append_tail_and_failed_replace_keep_the_previous_history() {
    let fixture = Fixture::new();
    let original = message("author", "message", "Исходный");
    fixture.storage.append(&fixture.room, &original, 1).unwrap();
    let edit = MessageChange::new(
        &original,
        &original.author,
        MessageOperation::Edit {
            text: "Новая версия".into(),
        },
    )
    .unwrap();
    assert!(
        save_change(
            &fixture.storage,
            &fixture.room,
            &original.author,
            &edit,
            &AtomicBool::new(false),
            || {
                fixture
                    .storage
                    .append(
                        &fixture.room,
                        &message("author", "tail", &"x".repeat(1024 * 1024 + 1)),
                        2,
                    )
                    .unwrap();
            },
            || {}
        )
        .is_err()
    );
    assert_eq!(
        fixture.storage.load(&fixture.room).unwrap()[0].message.text,
        "Исходный"
    );
    fixture.assert_clean();
    let before = fs::read(fixture.path()).unwrap();
    let held = std::cell::RefCell::new(None);
    assert!(
        save_change(
            &fixture.storage,
            &fixture.room,
            &original.author,
            &edit,
            &AtomicBool::new(false),
            || {},
            || {
                use std::os::windows::fs::OpenOptionsExt;
                *held.borrow_mut() = Some(
                    fs::OpenOptions::new()
                        .read(true)
                        .share_mode(0)
                        .open(fixture.path())
                        .unwrap(),
                );
            }
        )
        .is_err()
    );
    drop(held);
    assert_eq!(fs::read(fixture.path()).unwrap(), before);
    fixture.assert_clean();
}
