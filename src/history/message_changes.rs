use super::{
    HistoryStorage,
    rewrite::{RecordChange, RewriteKind, rewrite_room},
};
use crate::{chat::revisions::MessageChange, networking::room::ChatMessage};
use anyhow::Result;
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread::JoinHandle,
    time::Duration,
};

pub(crate) enum SaveEvent {
    Saved(Box<ChatMessage>),
    Failed(String),
}

#[derive(Debug)]
struct HistoryBusy;
impl std::fmt::Display for HistoryBusy {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("История изменилась во время сохранения")
    }
}
impl std::error::Error for HistoryBusy {}

fn save_with_retry(
    cancelled: &AtomicBool,
    mut save: impl FnMut() -> Result<ChatMessage>,
) -> Result<ChatMessage> {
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

pub(crate) struct MessageChangeJob {
    cancelled: Arc<AtomicBool>,
    events: mpsc::Receiver<SaveEvent>,
    worker: Option<JoinHandle<()>>,
}

impl MessageChangeJob {
    pub(crate) fn start(
        storage: HistoryStorage,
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
                let result = save_with_retry(&stopped, || {
                    save_change(&storage, &room_id, &author, &change, &stopped, || {}, || {})
                });
                let event = match result {
                    Ok(message) => SaveEvent::Saved(Box::new(message)),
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

    pub(crate) fn poll(&self) -> Option<SaveEvent> {
        match self.events.try_recv() {
            Ok(event) => Some(event),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => Some(SaveEvent::Failed(
                "Сохранение изменения сообщения прервано".into(),
            )),
        }
    }
}

impl Drop for MessageChangeJob {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
        if let Some(worker) = self.worker.take() {
            worker.thread().unpark();
            let _ = worker.join();
        }
    }
}

fn save_change(
    storage: &HistoryStorage,
    room_id: &str,
    author: &str,
    change: &MessageChange,
    cancelled: &AtomicBool,
    before_commit: impl FnOnce(),
    before_replace: impl FnOnce(),
) -> Result<ChatMessage> {
    change.validate()?;
    let mut saved: Option<ChatMessage> = None;
    let result = rewrite_room(
        storage,
        room_id,
        cancelled,
        |bytes| {
            let Ok(mut value) = serde_json::from_slice::<serde_json::Value>(bytes) else {
                return Ok(RecordChange::Keep);
            };
            if !value.is_object() {
                return Ok(RecordChange::Keep);
            }
            let Ok(mut message) = serde_json::from_value::<ChatMessage>(value.clone()) else {
                return Ok(RecordChange::Keep);
            };
            if message.author != author || message.id != change.message_id {
                return Ok(RecordChange::Keep);
            }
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
    saved.ok_or_else(|| anyhow::anyhow!("Сообщение не найдено в сохранённой истории"))
}

#[cfg(test)]
mod tests;
