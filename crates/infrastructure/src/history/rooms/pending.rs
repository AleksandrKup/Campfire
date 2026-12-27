use super::{HistoryRecord, HistoryStorage, Reply, message_changes::SavedChange};
use campfire_application::history::HistoryWriteState;
use campfire_domain::chat::{ChatMessage, identity::MessageKey, revisions::MessageChange};
use std::{
    collections::{HashMap, VecDeque},
    sync::{
        Arc, Mutex, TryLockError,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    thread,
    time::Duration,
};

// Pause normal intake after a sustained disk failure. In-flight events from
// the bounded channel can still be drained when a room is shutting down.
const RETRY_HIGH_WATER_MARK: usize = 128;

type PendingMessages<R> = HashMap<String, VecDeque<Arc<HistoryRecord<R>>>>;

#[derive(Default)]
struct Writer {
    retry_running: bool,
}

pub(super) struct PendingHistory<R: Reply> {
    writer: Mutex<Writer>,
    messages: Mutex<PendingMessages<R>>,
    retrying_changes: AtomicUsize,
}

impl<R: Reply> Default for PendingHistory<R> {
    fn default() -> Self {
        Self {
            writer: Mutex::default(),
            messages: Mutex::default(),
            retrying_changes: AtomicUsize::new(0),
        }
    }
}

impl<R: Reply> HistoryStorage<R> {
    pub(super) fn write_state(&self) -> HistoryWriteState {
        // Never block the session worker on disk writes. Lock in the same
        // order as queue_message, so the result covers an in-flight append.
        let writer = self.pending.writer.try_lock();
        let pending = self.pending.messages.lock().unwrap();
        if pending.values().map(VecDeque::len).sum::<usize>() >= RETRY_HIGH_WATER_MARK {
            HistoryWriteState::Full
        } else if !pending.is_empty() || self.pending.retrying_changes.load(Ordering::Acquire) != 0
        {
            HistoryWriteState::Retrying
        } else if writer.is_err() {
            HistoryWriteState::Writing
        } else {
            HistoryWriteState::Idle
        }
    }

    /// Keep a failed rewrite visible to the exit check until this worker
    /// succeeds, returns a permanent error or is explicitly cancelled.
    pub(super) fn retrying_change(&self) -> impl Drop + '_ {
        struct Retry<'a>(&'a AtomicUsize);
        impl Drop for Retry<'_> {
            fn drop(&mut self) {
                self.0.fetch_sub(1, Ordering::Release);
            }
        }
        let count = &self.pending.retrying_changes;
        count.fetch_add(1, Ordering::Release);
        Retry(count)
    }

    fn has_pending_messages(&self, room: &str) -> bool {
        self.pending.messages.lock().unwrap().contains_key(room)
    }

    pub(super) fn queue_message(
        &self,
        room: &str,
        message: &ChatMessage<R>,
        received_at: u64,
    ) -> Option<u64> {
        let mut writer = self.pending.writer.lock().unwrap();
        let had_pending = self.pending.messages.lock().unwrap().contains_key(room);
        if !had_pending {
            match self.append_located(room, message, received_at) {
                Ok(offset) => return Some(offset),
                Err(error) => eprintln!("history append: {error:#}"),
            }
        }
        let mut pending = self.pending.messages.lock().unwrap();
        pending
            .entry(room.to_owned())
            .or_default()
            .push_back(Arc::new(HistoryRecord {
                message: message.clone(),
                local_received_at: Some(received_at),
            }));
        drop(pending);
        if !writer.retry_running {
            let storage = self.clone();
            match thread::Builder::new()
                .name("campfire-history-retry".into())
                .spawn(move || storage.run_retries())
            {
                Ok(_) => writer.retry_running = true,
                Err(error) => eprintln!("start history retry: {error}"),
            }
        }
        None
    }

    fn run_retries(&self) {
        loop {
            thread::sleep(Duration::from_secs(2));
            self.retry_pending_messages();
            // A shutdown flush may empty the queue while this worker sleeps.
            // Check for new rows and retire under the same lock as enqueue.
            let mut writer = self.pending.writer.lock().unwrap();
            if Arc::strong_count(&self.pending) == 1
                || self.pending.messages.lock().unwrap().is_empty()
            {
                writer.retry_running = false;
                return;
            }
        }
    }

    // Serialize a single append with its dequeue. Other rooms must be able to
    // write between retries, even when one room has a large backlog.
    pub(super) fn retry_pending_messages(&self) -> bool {
        let rooms: Vec<_> = {
            // A shutdown flush also waits for an append currently deciding
            // whether the message needs to be queued.
            let _writer = self.pending.writer.lock().unwrap();
            let pending = self.pending.messages.lock().unwrap();
            if pending.is_empty() {
                return true;
            }
            pending.keys().cloned().collect()
        };
        for room in rooms {
            loop {
                let _writer = self.pending.writer.lock().unwrap();
                let record = {
                    let pending = self.pending.messages.lock().unwrap();
                    pending.get(&room).and_then(|queue| queue.front().cloned())
                };
                let Some(record) = record else { break };
                if self
                    .append_located(&room, &record.message, record.received_at())
                    .is_err()
                {
                    break;
                }
                let mut pending = self.pending.messages.lock().unwrap();
                let queue = pending.get_mut(&room).expect("retry owns the writer");
                queue.pop_front();
                if queue.is_empty() {
                    pending.remove(&room);
                    // Decide to exit before releasing the locks. A new first
                    // enqueue after this point will start its own worker.
                    if pending.is_empty() {
                        return true;
                    }
                    break;
                }
            }
        }
        // The automatic retry and an explicit flush may finish each other's work.
        self.pending.messages.lock().unwrap().is_empty()
    }

    /// A failed append leaves this queue as the authoritative copy. Serialize
    /// revisions with retries so a late append cannot restore deleted content.
    pub(super) fn revise_pending(
        &self,
        room: &str,
        author: &str,
        change: &MessageChange,
        cancelled: &AtomicBool,
    ) -> anyhow::Result<Option<SavedChange<R>>> {
        if !self.has_pending_messages(room) {
            return Ok(None);
        }
        let _writer = match self.pending.writer.try_lock() {
            Ok(writer) => writer,
            Err(TryLockError::WouldBlock) => return Err(super::message_changes::HistoryBusy.into()),
            Err(TryLockError::Poisoned(_)) => anyhow::bail!("History writer failed"),
        };
        let mut pending = self.pending.messages.lock().unwrap();
        let Some(record) = pending.get_mut(room).and_then(|queue| {
            queue
                .iter_mut()
                .find(|row| row.message.author == author && row.message.id == change.message_id)
        }) else {
            // A retry won the race. Apply the change to the journal instead.
            return Ok(None);
        };
        anyhow::ensure!(
            !cancelled.load(Ordering::Relaxed),
            "Сохранение изменения отменено"
        );
        let message = &mut Arc::make_mut(record).message;
        let changed = change.apply_to(author, message)?;
        Ok(Some(SavedChange {
            message: message.clone(),
            changed,
        }))
    }

    pub(super) fn pending_room_messages(&self, room: &str) -> Vec<Arc<HistoryRecord<R>>> {
        self.pending
            .messages
            .lock()
            .unwrap()
            .get(room)
            .map(|queue| queue.iter().cloned().collect())
            .unwrap_or_default()
    }

    pub(super) fn message_is_pending(&self, room: &str, key: &MessageKey) -> bool {
        self.pending
            .messages
            .lock()
            .unwrap()
            .get(room)
            .is_some_and(|queue| queue.iter().any(|record| key.matches(&record.message)))
    }
}

#[cfg(feature = "test-support")]
pub mod test_support {
    use super::*;
    use campfire_application::history::RoomHistory;
    use campfire_domain::chat::channels::TextChannel;
    use std::{fs, path::Path};

    pub fn unwritten_history_rows_reload_and_survive_ordered_retry(fixtures: &Path) {
        let directory = fixtures.join(format!("pending-chat-{}", rand::random::<u64>()));
        fs::create_dir_all(&directory).unwrap();
        let room = "a".repeat(64);
        let storage = HistoryStorage::new(directory, |_| true);
        let path = storage.room_path(&room).unwrap();
        assert_eq!(storage.write_state(), HistoryWriteState::Idle);
        {
            let _writing = storage.pending.writer.lock().unwrap();
            assert_eq!(storage.write_state(), HistoryWriteState::Writing);
        }
        let mut startup = storage.build_timeline(&room).unwrap();
        fs::create_dir(&path).unwrap();
        for receipt in [42, 43] {
            let message: ChatMessage<serde_json::Value> =
                serde_json::from_value(serde_json::json!({
                    "id": receipt.to_string(), "author": "author", "name": "Имя",
                    "text": "Сообщение", "timestamp": 10,
                    "attachment": {
                        "id": format!("file-{receipt}"), "name": "file.txt",
                        "size": 1, "sha256": "a".repeat(64)
                    },
                }))
                .unwrap();
            assert_eq!(storage.queue_message(&room, &message, receipt), None);
            assert!(storage.message_is_pending(&room, &MessageKey::from(&message)));
            assert!(startup.index.add(&message, None, receipt));
        }
        assert_eq!(storage.write_state(), HistoryWriteState::Retrying);
        // The limit counts unsaved records in other rooms as well.
        {
            let _writing = storage.pending.writer.lock().unwrap();
            let other = "b".repeat(64);
            let record = storage.pending_room_messages(&room)[0].clone();
            let backlog = VecDeque::from(vec![record; RETRY_HIGH_WATER_MARK - 2]);
            storage
                .pending
                .messages
                .lock()
                .unwrap()
                .insert(other.clone(), backlog);
            assert_eq!(storage.write_state(), HistoryWriteState::Full);
            storage.pending.messages.lock().unwrap().remove(&other);
        }
        let rows = startup.index.rows(TextChannel::General);
        let receipts = || {
            storage
                .timeline_rows(&room, rows)
                .unwrap()
                .iter()
                .map(HistoryRecord::received_at)
                .collect::<Vec<_>>()
        };
        assert_eq!(receipts(), [42, 43]);
        // Keep a read snapshot alive as the history worker would. Revisions
        // must update only the current copy and survive the eventual retry.
        use super::super::message_changes::{MessageChangeJob, SaveEvent};
        use campfire_domain::chat::revisions::MessageOperation;
        let apply = |change| {
            let job =
                MessageChangeJob::start(storage.clone(), room.clone(), "author".into(), change)
                    .unwrap();
            let deadline = std::time::Instant::now() + Duration::from_secs(3);
            loop {
                match job.poll() {
                    Some(SaveEvent::Saved(_)) => break true,
                    Some(SaveEvent::Unchanged) => break false,
                    Some(SaveEvent::Retrying) => {
                        panic!("a queued revision should not need disk I/O")
                    }
                    Some(SaveEvent::Failed(error)) => panic!("{error}"),
                    None => {
                        assert!(std::time::Instant::now() < deadline);
                        thread::sleep(Duration::from_millis(2));
                    }
                }
            }
        };
        let old_page = storage.pending_room_messages(&room);
        for (row, operation) in old_page.iter().zip([
            MessageOperation::Edit {
                text: "Исправлено".into(),
            },
            MessageOperation::Delete,
        ]) {
            let change =
                MessageChange::new(&row.message, "author", operation, "a".repeat(32), 50).unwrap();
            assert!(apply(change.clone()));
            assert!(!apply(change));
        }
        assert!(!old_page[1].message.is_deleted());
        let revised = storage.timeline_rows(&room, rows).unwrap();
        assert_eq!(revised[0].message.text, "Исправлено");
        assert!(revised[1].message.is_deleted());
        let reopened = storage.build_timeline(&room).unwrap();
        assert_eq!(reopened.index.rows(TextChannel::General).len(), 2);
        let catalog = |scope: &str, flush: bool| {
            let mut rows = Vec::new();
            storage
                .visit(scope, |record| {
                    if flush && rows.is_empty() {
                        assert!(storage.flush_pending_messages());
                    }
                    rows.push((record.received_at(), record.message.has_files()));
                })
                .unwrap();
            rows
        };
        assert_eq!(catalog(&room, false), [(42, true), (43, false)]);
        assert!(!storage.flush_pending_messages());
        let queued = storage.pending_room_messages(&room);
        fs::remove_dir(path).unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(8);
        while storage.write_state() != HistoryWriteState::Idle {
            assert!(
                std::time::Instant::now() < deadline,
                "the automatic retry did not save the queue"
            );
            thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(receipts(), [42, 43]);
        let persisted = storage.load(&room).unwrap();
        assert_eq!(persisted.len(), 2);
        assert_eq!(persisted[0].message.text, "Исправлено");
        assert!(persisted[1].message.is_deleted());
        assert!(persisted[1].message.text.is_empty());
        for record in &persisted {
            assert!(!apply(
                MessageChange::from_snapshot(&record.message)
                    .unwrap()
                    .unwrap()
            ));
        }

        // Recreate the same tail without a timer. Flush inside the visitor to
        // exercise the overlap between a journal scan and a successful retry.
        let other_room = "c".repeat(64);
        let mut other_author = queued[0].message.clone();
        other_author.author = "other".into();
        storage
            .pending
            .messages
            .lock()
            .unwrap()
            .insert(other_room.clone(), queued.into());
        assert_eq!(catalog(&other_room, false), [(42, true), (43, false)]);
        storage.append(&other_room, &other_author, 41).unwrap();
        let expected = [(41, true), (42, true), (43, false)];
        assert_eq!(catalog(&other_room, false), expected);
        assert_eq!(catalog(&other_room, true), expected);
        assert_eq!(storage.write_state(), HistoryWriteState::Idle);
        assert_eq!(storage.load(&other_room).unwrap().len(), 3);
        assert_eq!(catalog(&other_room, false), expected);

        // Model the interval between a forced flush and the sleeping worker's
        // next retry. A second failure must not create another worker.
        let next = HistoryStorage::new(storage.directory.clone(), |_| true);
        let retry = next.clone();
        let waiting_room = "d".repeat(64);
        let waiting_path = next.room_path(&waiting_room).unwrap();
        fs::create_dir(&waiting_path).unwrap();
        next.pending.writer.lock().unwrap().retry_running = true;
        assert!(
            next.queue_message(&waiting_room, &other_author, 51)
                .is_none()
        );
        assert_eq!(Arc::strong_count(&next.pending), 2);
        fs::remove_dir(waiting_path).unwrap();
        assert!(retry.flush_pending_messages());
        assert_eq!(next.load(&waiting_room).unwrap().len(), 1);
    }
}
