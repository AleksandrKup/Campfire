use super::{HistoryRecord, HistoryStorage, Reply};
use campfire_domain::chat::{ChatMessage, identity::MessageKey};
use std::{
    collections::{HashMap, VecDeque},
    sync::{Arc, Mutex},
    thread,
    time::Duration,
};

type PendingMessages<R> = HashMap<String, VecDeque<Arc<HistoryRecord<R>>>>;

pub(super) struct PendingHistory<R: Reply> {
    writer: Mutex<()>,
    messages: Mutex<PendingMessages<R>>,
}

impl<R: Reply> Default for PendingHistory<R> {
    fn default() -> Self {
        Self {
            writer: Mutex::default(),
            messages: Mutex::default(),
        }
    }
}

impl<R: Reply> HistoryStorage<R> {
    pub(super) fn has_pending_messages(&self, room: &str) -> bool {
        self.pending.messages.lock().unwrap().contains_key(room)
    }

    pub(super) fn queue_message(
        &self,
        room: &str,
        message: &ChatMessage<R>,
        received_at: u64,
    ) -> Option<u64> {
        let _writer = self.pending.writer.lock().unwrap();
        let had_pending = self.pending.messages.lock().unwrap().contains_key(room);
        if !had_pending {
            match self.append_located(room, message, received_at) {
                Ok(offset) => return Some(offset),
                Err(error) => eprintln!("history append: {error:#}"),
            }
        }
        let mut pending = self.pending.messages.lock().unwrap();
        let start_worker = pending.is_empty();
        pending
            .entry(room.to_owned())
            .or_default()
            .push_back(Arc::new(HistoryRecord {
                message: message.clone(),
                local_received_at: Some(received_at),
            }));
        drop(pending);
        if start_worker {
            let storage = self.clone();
            thread::spawn(move || {
                thread::sleep(Duration::from_secs(2));
                while !storage.retry_pending_messages() {
                    thread::sleep(Duration::from_secs(2));
                }
            });
        }
        None
    }

    // Serialize appends and retries so later messages in the same room cannot
    // overtake a failed write. The UI and history readers only lock the queue.
    fn retry_pending_messages(&self) -> bool {
        let _writer = self.pending.writer.lock().unwrap();
        let rooms: Vec<_> = self
            .pending
            .messages
            .lock()
            .unwrap()
            .keys()
            .cloned()
            .collect();
        for room in rooms {
            while let Some(record) = {
                let pending = self.pending.messages.lock().unwrap();
                pending.get(&room).and_then(|queue| queue.front().cloned())
            } {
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
                }
            }
        }
        self.pending.messages.lock().unwrap().is_empty()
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
    use campfire_domain::chat::channels::TextChannel;
    use std::{fs, path::Path};

    pub fn unwritten_history_rows_reload_and_survive_ordered_retry(fixtures: &Path) {
        let directory = fixtures.join(format!("pending-chat-{}", rand::random::<u64>()));
        fs::create_dir_all(&directory).unwrap();
        let room = "a".repeat(64);
        let storage = HistoryStorage::new(directory, |_| true);
        let path = storage.room_path(&room).unwrap();
        let mut startup = storage.build_timeline(&room).unwrap();
        fs::create_dir(&path).unwrap();
        for receipt in [42, 43] {
            let message: ChatMessage<serde_json::Value> =
                serde_json::from_value(serde_json::json!({
                    "id": receipt.to_string(), "author": "author", "name": "Имя",
                    "text": "Сообщение", "timestamp": 10,
                }))
                .unwrap();
            assert_eq!(storage.queue_message(&room, &message, receipt), None);
            assert!(storage.message_is_pending(&room, &MessageKey::from(&message)));
            assert!(startup.index.add(&message, None, receipt));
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
        let reopened = storage.build_timeline(&room).unwrap();
        assert_eq!(reopened.index.rows(TextChannel::General).len(), 2);
        assert!(!storage.retry_pending_messages());
        fs::remove_dir(path).unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(8);
        while storage.has_pending_messages(&room) {
            assert!(
                std::time::Instant::now() < deadline,
                "the automatic retry did not save the queue"
            );
            thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(receipts(), [42, 43]);
        assert_eq!(storage.load(&room).unwrap().len(), 2);
    }
}
