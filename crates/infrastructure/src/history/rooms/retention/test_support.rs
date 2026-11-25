//! Tests invoked from the isolated desktop fixture runner.

use super::*;
use campfire_application::history::RetentionSettings;
use campfire_domain::chat::ChatMessage;
use std::{
    fs::OpenOptions,
    io::Write,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

struct Fixture<'fixtures> {
    fixtures: &'fixtures Path,
    root: PathBuf,
    storage: HistoryStorage<serde_json::Value>,
    room: String,
}
impl<'fixtures> Fixture<'fixtures> {
    fn new(fixtures: &'fixtures Path) -> Self {
        let root = fixtures.join(format!("history-retention-{}", crate::random_id()));
        let directory = root.join("DataCampfire/Chats");
        fs::create_dir_all(&directory).unwrap();
        fs::create_dir_all(root.join("DataCampfire/Settings")).unwrap();
        fs::create_dir_all(root.join("DataCampfire/Files")).unwrap();
        Self {
            fixtures,
            root,
            storage: HistoryStorage::new(directory, |_| true),
            room: "a".repeat(64),
        }
    }
    fn path(&self) -> PathBuf {
        self.storage.room_path(&self.room).unwrap()
    }
    fn assert_no_temporary_files(&self) {
        assert!(
            !fs::read_dir(&self.storage.directory)
                .unwrap()
                .flatten()
                .any(|entry| entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with(".history-rewrite-"))
        );
    }
}
impl Drop for Fixture<'_> {
    fn drop(&mut self) {
        assert!(self.root.starts_with(self.fixtures) && self.root != self.fixtures);
        let _ = fs::remove_dir_all(&self.root);
    }
}
fn message(id: &str, timestamp: u64) -> ChatMessage<serde_json::Value> {
    serde_json::from_value(serde_json::json!({"id":id,"author":"author-a","name":"Друг","text":format!("Сообщение {id}"),"timestamp":timestamp})).unwrap()
}

pub fn cleanup_keeps_the_open_room_archive_until_it_is_available(fixtures: &Path) {
    let fixture = Fixture::new(fixtures);
    let other_room = "b".repeat(64);
    for room in [&fixture.room, &other_room] {
        fixture.storage.append(room, &message("old", 0), 0).unwrap();
    }
    let (events, receiver) = mpsc::sync_channel(2);
    let summary = cleanup(
        &fixture.storage,
        RetentionPeriod::SevenDays,
        None,
        Some(&fixture.room),
        &AtomicBool::new(false),
        &events,
    )
    .unwrap();
    assert_eq!(summary.removed_messages, 1);
    assert!(
        matches!(receiver.try_recv().unwrap(), CleanupEvent::Pruned { room_id } if room_id == other_room)
    );
    assert_eq!(fixture.storage.load(&fixture.room).unwrap().len(), 1);
    assert!(fixture.storage.load(&other_room).unwrap().is_empty());

    let summary = cleanup(
        &fixture.storage,
        RetentionPeriod::SevenDays,
        Some(std::slice::from_ref(&fixture.room)),
        None,
        &AtomicBool::new(false),
        &events,
    )
    .unwrap();
    assert_eq!(summary.removed_messages, 1);
    assert!(fixture.storage.load(&fixture.room).unwrap().is_empty());
}

pub fn retention_uses_local_receipt_time_and_preserves_legacy_corrupt_and_oversized_records(
    fixtures: &Path,
) {
    let fixture = Fixture::new(fixtures);
    fixture
        .storage
        .append(&fixture.room, &message("expired", 10_000), 10)
        .unwrap();
    fixture
        .storage
        .append(
            &fixture.room,
            &message("fresh-with-old-sender-clock", 1),
            100,
        )
        .unwrap();
    let mut preserved = b"broken\0 record\n".to_vec();
    preserved.extend(vec![0xff; 600 * 1024]);
    preserved.push(b'\n');
    let mut file = OpenOptions::new()
        .append(true)
        .open(fixture.path())
        .unwrap();
    file.write_all(&preserved).unwrap();
    let mut legacy = serde_json::to_vec(&message("legacy-boundary", 50)).unwrap();
    legacy.push(b'\n');
    file.write_all(&legacy).unwrap();
    drop(file);
    let result = prune_room(
        &fixture.storage,
        &fixture.room,
        50,
        &AtomicBool::new(false),
        || {},
    )
    .unwrap();
    assert!(matches!(
        result,
        PruneResult::Pruned {
            removed: 1,
            unknown: 2
        }
    ));
    let bytes = fs::read(fixture.path()).unwrap();
    assert!(
        bytes
            .windows(preserved.len())
            .any(|window| window == preserved)
    );
    let loaded = fixture.storage.load(&fixture.room).unwrap();
    assert_eq!(
        loaded
            .iter()
            .map(|record| record.message.id.as_str())
            .collect::<Vec<_>>(),
        ["fresh-with-old-sender-clock", "legacy-boundary"]
    );
    assert_eq!(loaded[0].received_at(), 100);
    assert_eq!(loaded[1].received_at(), 50);
    fixture.assert_no_temporary_files();
}

pub fn concurrent_append_is_preserved_when_the_scanned_file_is_replaced(fixtures: &Path) {
    let fixture = Fixture::new(fixtures);
    fixture
        .storage
        .append(&fixture.room, &message("expired", 10), 10)
        .unwrap();
    fixture
        .storage
        .append(&fixture.room, &message("kept", 100), 100)
        .unwrap();
    let storage = fixture.storage.clone();
    let room = fixture.room.clone();
    let (begin, waiting) = mpsc::channel();
    let (done, completion) = mpsc::channel();
    let writer = std::thread::spawn(move || {
        waiting.recv_timeout(Duration::from_secs(3)).unwrap();
        storage
            .append(&room, &message("arrived-during-cleanup", 2), 200)
            .unwrap();
        done.send(()).unwrap();
    });
    let result = prune_room(
        &fixture.storage,
        &fixture.room,
        50,
        &AtomicBool::new(false),
        || {
            begin.send(()).unwrap();
            completion.recv_timeout(Duration::from_secs(3)).unwrap();
        },
    )
    .unwrap();
    writer.join().unwrap();
    assert!(matches!(result, PruneResult::Pruned { removed: 1, .. }));
    let loaded = fixture.storage.load(&fixture.room).unwrap();
    assert_eq!(
        loaded
            .iter()
            .map(|record| record.message.id.as_str())
            .collect::<Vec<_>>(),
        ["kept", "arrived-during-cleanup"]
    );
    assert_eq!(loaded[1].received_at(), 200);
    fixture.assert_no_temporary_files();
}

pub fn a_large_append_tail_or_another_replacement_prevents_a_stale_commit(fixtures: &Path) {
    let fixture = Fixture::new(fixtures);
    fixture
        .storage
        .append(&fixture.room, &message("expired", 10), 10)
        .unwrap();
    let result = prune_room(
        &fixture.storage,
        &fixture.room,
        50,
        &AtomicBool::new(false),
        || {
            for index in 0..70 {
                let mut appended = message(&format!("new-{index}"), 100);
                appended.text = "x".repeat(16_384);
                fixture
                    .storage
                    .append(&fixture.room, &appended, 100)
                    .unwrap();
            }
        },
    )
    .unwrap();
    assert!(matches!(result, PruneResult::Busy));
    assert_eq!(fixture.storage.load(&fixture.room).unwrap().len(), 71);
    let mut replacement = serde_json::to_vec(&message("other-replacement", 500)).unwrap();
    replacement.push(b'\n');
    replacement.resize(
        fs::metadata(fixture.path()).unwrap().len() as usize + 32,
        b' ',
    );
    let result = prune_room(
        &fixture.storage,
        &fixture.room,
        50,
        &AtomicBool::new(false),
        || {
            let mut generations = fixture.storage.generations.lock().unwrap();
            fs::write(fixture.path(), &replacement).unwrap();
            generations.insert(fixture.room.clone(), 1);
        },
    )
    .unwrap();
    assert!(matches!(result, PruneResult::Busy));
    assert_eq!(fs::read(fixture.path()).unwrap(), replacement);
    fixture.assert_no_temporary_files();
}

pub fn unknown_receipt_metadata_keeps_a_message_visible_and_ineligible_for_automatic_deletion(
    fixtures: &Path,
) {
    let fixture = Fixture::new(fixtures);
    let mut record = serde_json::to_value(message("unknown-receipt", 0)).unwrap();
    record["local_received_at"] = serde_json::json!("future-format");
    let bytes = serde_json::to_vec(&record).unwrap();
    fs::write(fixture.path(), &bytes).unwrap();
    let result = prune_room(
        &fixture.storage,
        &fixture.room,
        50,
        &AtomicBool::new(false),
        || {},
    )
    .unwrap();
    assert!(matches!(result, PruneResult::Unchanged { unknown: 1 }));
    assert_eq!(fs::read(fixture.path()).unwrap(), bytes);
    let loaded = fixture.storage.load(&fixture.room).unwrap();
    assert_eq!(loaded.len(), 1);
    assert_eq!(loaded[0].message.id, "unknown-receipt");
    assert_eq!(loaded[0].received_at(), u64::MAX);
    fixture.assert_no_temporary_files();
}

pub fn cancelled_cleanup_and_off_policy_leave_files_unchanged_and_new_appends_survive_partial_lines(
    fixtures: &Path,
) {
    let fixture = Fixture::new(fixtures);
    let partial = b"{incomplete-message";
    fs::write(fixture.path(), partial).unwrap();
    fixture
        .storage
        .append(&fixture.room, &message("after-interruption", 100), 100)
        .unwrap();
    let before = fs::read(fixture.path()).unwrap();
    assert_eq!(fixture.storage.load(&fixture.room).unwrap().len(), 1);
    assert!(before.starts_with(b"{incomplete-message\n"));
    assert!(
        prune_room(
            &fixture.storage,
            &fixture.room,
            500,
            &AtomicBool::new(true),
            || {}
        )
        .is_err()
    );
    let summary = cleanup(
        &fixture.storage,
        RetentionPeriod::Forever,
        None,
        None,
        &AtomicBool::new(false),
        &mpsc::sync_channel(1).0,
    )
    .unwrap();
    assert_eq!(summary.removed_messages, 0);
    assert_eq!(fs::read(fixture.path()).unwrap(), before);
    assert!(
        fixture
            .storage
            .append("../escape", &message("bad", 0), 0)
            .is_err()
    );
    fixture.assert_no_temporary_files();
}

pub fn a_background_job_updates_only_room_journals_and_never_removes_attachments(fixtures: &Path) {
    let fixture = Fixture::new(fixtures);
    fixture
        .storage
        .append(&fixture.room, &message("old", 0), 0)
        .unwrap();
    let note = fixture.storage.directory.join("notes.jsonl");
    let download = fixture.root.join("DataCampfire/Files/keep.bin");
    fs::write(&note, b"private note").unwrap();
    fs::write(&download, b"downloaded file").unwrap();
    let job = CleanupJob::start_excluding(
        fixture.storage.clone(),
        RetentionPeriod::SevenDays,
        None,
        None,
    )
    .unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    let summary = loop {
        match job.poll().unwrap() {
            Some(CleanupEvent::Pruned { room_id }) => {
                assert_eq!(room_id, fixture.room);
            }
            Some(CleanupEvent::Finished(summary)) => break summary,
            Some(CleanupEvent::Failed(error)) => panic!("{error}"),
            None => {
                assert!(Instant::now() < deadline);
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    };
    drop(job);
    assert_eq!(summary.removed_messages, 1);
    assert_eq!(summary.updated_files, 1);
    assert!(fixture.storage.load(&fixture.room).unwrap().is_empty());
    assert_eq!(fs::read(note).unwrap(), b"private note");
    assert_eq!(fs::read(download).unwrap(), b"downloaded file");
    fixture.assert_no_temporary_files();
}

pub fn cancellation_after_the_final_tail_sync_preserves_the_original_journal(fixtures: &Path) {
    let fixture = Fixture::new(fixtures);
    fixture
        .storage
        .append(&fixture.room, &message("expired", 10), 10)
        .unwrap();
    let before = fs::read(fixture.path()).unwrap();
    let cancelled = AtomicBool::new(false);
    let result = prune_room_with_commit_hooks(
        &fixture.storage,
        &fixture.room,
        50,
        &cancelled,
        || {
            fixture
                .storage
                .append(&fixture.room, &message("new-tail", 100), 100)
                .unwrap();
        },
        || cancelled.store(true, Ordering::Relaxed),
    );
    assert!(result.is_err());
    let bytes = fs::read(fixture.path()).unwrap();
    assert!(bytes.starts_with(&before));
    let records = fixture.storage.load(&fixture.room).unwrap();
    assert_eq!(
        records
            .iter()
            .map(|record| record.message.id.as_str())
            .collect::<Vec<_>>(),
        ["expired", "new-tail"]
    );
    fixture.assert_no_temporary_files();
}

pub fn corrupt_or_newer_policy_does_not_recover_a_destructive_backup_or_modify_configuration(
    fixtures: &Path,
) {
    let fixture = Fixture::new(fixtures);
    let settings = fixture.root.join("DataCampfire/Settings");
    let path = settings.join("history-retention.json");
    let policy = JsonRetentionSettings(settings.clone());
    assert_eq!(policy.load_period().unwrap(), RetentionPeriod::Forever);
    policy.save_period(RetentionPeriod::SevenDays).unwrap();
    assert_eq!(policy.load_period().unwrap(), RetentionPeriod::SevenDays);
    fs::rename(&path, settings.join("history-retention.backup.json")).unwrap();
    for bytes in [
        b"{".as_slice(),
        br#"{"schema_version":2,"period":"seven_days"}"#.as_slice(),
    ] {
        fs::write(&path, bytes).unwrap();
        assert!(policy.load_period().is_err());
        assert_eq!(fs::read(&path).unwrap(), bytes);
    }
    assert_eq!(RetentionPeriod::SevenDays.cutoff(10), Some(0));
}

#[cfg(windows)]
pub fn a_blocked_atomic_replacement_preserves_the_original_and_removes_its_temporary_copy(
    fixtures: &Path,
) {
    use std::os::windows::fs::OpenOptionsExt;
    let fixture = Fixture::new(fixtures);
    fixture
        .storage
        .append(&fixture.room, &message("old", 10), 10)
        .unwrap();
    let before = fs::read(fixture.path()).unwrap();
    let held = OpenOptions::new()
        .read(true)
        .share_mode(0x1 | 0x2)
        .open(fixture.path())
        .unwrap();
    assert!(
        prune_room(
            &fixture.storage,
            &fixture.room,
            50,
            &AtomicBool::new(false),
            || {}
        )
        .is_err()
    );
    assert_eq!(fs::read(fixture.path()).unwrap(), before);
    fixture.assert_no_temporary_files();
    drop(held);
    assert!(matches!(
        prune_room(
            &fixture.storage,
            &fixture.room,
            50,
            &AtomicBool::new(false),
            || {}
        )
        .unwrap(),
        PruneResult::Pruned { removed: 1, .. }
    ));
}
