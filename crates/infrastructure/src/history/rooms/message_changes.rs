//! Persistent edits and deletions for the room journal.

use super::{
    HistoryStorage, Reply,
    rewrite::{RecordChange, RewriteKind, rewrite_room},
};
use anyhow::Result;
use campfire_domain::chat::{ChatMessage, revisions::MessageChange};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread::JoinHandle,
    time::Duration,
};

pub enum SaveEvent<R: Reply> {
    Saved(Box<ChatMessage<R>>),
    /// The current revision already covers this replay or stale change.
    Unchanged,
    /// Sent once on a storage failure. The worker keeps the same revision.
    Retrying,
    Failed(String),
}

pub(super) struct SavedChange<R: Reply> {
    pub(super) message: ChatMessage<R>,
    pub(super) changed: bool,
}

#[derive(Debug)]
pub(super) struct HistoryBusy;
impl std::fmt::Display for HistoryBusy {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("История изменилась во время сохранения")
    }
}
impl std::error::Error for HistoryBusy {}

fn save_with_retry<R: Reply>(
    cancelled: &AtomicBool,
    mut save: impl FnMut() -> Result<SavedChange<R>>,
) -> Result<SavedChange<R>> {
    let mut delay = Duration::from_millis(100);
    loop {
        if cancelled.load(Ordering::Relaxed) {
            anyhow::bail!("Сохранение изменения отменено");
        }
        match save() {
            Err(error) if error.is::<HistoryBusy>() => {
                std::thread::park_timeout(delay);
                delay = (delay * 2).min(Duration::from_secs(1));
            }
            result => return result,
        }
    }
}

pub struct MessageChangeJob<R: Reply> {
    cancelled: Arc<AtomicBool>,
    events: mpsc::Receiver<SaveEvent<R>>,
    worker: Option<JoinHandle<()>>,
}

impl<R: Reply> MessageChangeJob<R> {
    pub fn start(
        storage: HistoryStorage<R>,
        room_id: String,
        author: String,
        change: MessageChange,
    ) -> Result<Self> {
        change.validate()?;
        let cancelled = Arc::new(AtomicBool::new(false));
        let stopped = cancelled.clone();
        let (sender, events) = mpsc::channel();
        let worker = std::thread::Builder::new()
            .name("campfire-message-change".into())
            .spawn(move || {
                let mut retrying = None;
                let result = save_with_retry(&stopped, || {
                    let result =
                        save_change(&storage, &room_id, &author, &change, &stopped, || {}, || {});
                    if let Err(error) = &result
                        && error.is::<std::io::Error>()
                    {
                        if retrying.is_none() {
                            eprintln!("retrying message revision: {error:#}");
                            retrying = Some(storage.retrying_change());
                            let _ = sender.send(SaveEvent::Retrying);
                        }
                        // Reuse the interruptible backoff for concurrent rewrites.
                        return Err(HistoryBusy.into());
                    }
                    result
                });
                let event = match result {
                    Ok(saved) if saved.changed => SaveEvent::Saved(Box::new(saved.message)),
                    Ok(_) => SaveEvent::Unchanged,
                    Err(error) => SaveEvent::Failed(format!(
                        "Не удалось сохранить изменение сообщения: {error:#}"
                    )),
                };
                let _ = sender.send(event);
            })?;
        Ok(Self {
            cancelled,
            events,
            worker: Some(worker),
        })
    }

    pub fn poll(&self) -> Option<SaveEvent<R>> {
        match self.events.try_recv() {
            Ok(event) => Some(event),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => Some(SaveEvent::Failed(
                "Сохранение изменения сообщения прервано".into(),
            )),
        }
    }
}

impl<R: Reply> Drop for MessageChangeJob<R> {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
        if let Some(worker) = self.worker.take() {
            worker.thread().unpark();
            let _ = worker.join();
        }
    }
}

// Read only the identity on the common path. Decoding the full JSON tree,
// reply and attachment metadata for every unrelated row stalls large chats.
#[derive(serde::Deserialize)]
struct RecordIdentity<'a> {
    #[serde(borrow)]
    author: std::borrow::Cow<'a, str>,
    #[serde(borrow)]
    id: std::borrow::Cow<'a, str>,
}

fn save_change<R: Reply>(
    storage: &HistoryStorage<R>,
    room_id: &str,
    author: &str,
    change: &MessageChange,
    cancelled: &AtomicBool,
    before_commit: impl FnOnce(),
    before_replace: impl FnOnce(),
) -> Result<SavedChange<R>> {
    change.validate()?;
    if let Some(saved) = storage.revise_pending(room_id, author, change, cancelled)? {
        return Ok(saved);
    }
    let mut saved: Option<ChatMessage<R>> = None;
    let result = rewrite_room(
        storage,
        room_id,
        cancelled,
        |bytes| {
            let Ok(identity) = serde_json::from_slice::<RecordIdentity<'_>>(bytes) else {
                return Ok(RecordChange::Keep);
            };
            if identity.author != author || identity.id != change.message_id.as_str() {
                return Ok(RecordChange::Keep);
            }
            let Ok(mut value) = serde_json::from_slice::<serde_json::Value>(bytes) else {
                return Ok(RecordChange::Keep);
            };
            if !value.is_object() {
                return Ok(RecordChange::Keep);
            }
            let Ok(mut message) = serde_json::from_slice::<ChatMessage<R>>(bytes) else {
                return Ok(RecordChange::Keep);
            };
            let changed = change.apply_to(author, &mut message)?;
            if let Some(previous) = &mut saved {
                previous.merge_revision(&message)?;
            } else {
                saved = Some(message.clone());
            }
            if !changed {
                return Ok(RecordChange::Keep);
            }
            let updated = serde_json::to_value(&message)?;
            let object = value
                .as_object_mut()
                .expect("A message record is an object");
            for field in [
                "text",
                "attachment",
                "attachments",
                "image_previews",
                "media",
                "reply_to",
                "revision",
            ] {
                if let Some(value) = updated.get(field) {
                    object.insert(field.into(), value.clone());
                } else {
                    object.remove(field);
                }
            }
            let mut bytes = serde_json::to_vec(&value)?;
            bytes.push(b'\n');
            Ok(RecordChange::Replace(bytes))
        },
        before_commit,
        before_replace,
    )?;
    if matches!(result.kind, RewriteKind::Busy) {
        return Err(HistoryBusy.into());
    }
    // A missing record is still an error. For duplicate rows the whole rewrite
    // determines whether anything changed, regardless of which row came last.
    Ok(SavedChange {
        message: saved
            .ok_or_else(|| anyhow::anyhow!("Сообщение не найдено в сохранённой истории"))?,
        changed: matches!(result.kind, RewriteKind::Committed),
    })
}

#[cfg(feature = "test-support")]
pub mod test_support;
