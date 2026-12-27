use super::{Event, timestamp};
use crate::event_queue::deliver;
use crate::{
    chat::MessageKey,
    history::{HistoryService, Startup},
};
use campfire_application::room::notice::Notice;
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex, mpsc::Receiver},
};
use tokio::sync::{mpsc, watch};

type HistorySnapshot = anyhow::Result<Startup>;

#[derive(Clone, Default)]
pub(super) struct InitialHistory(Arc<Mutex<RoomHistory>>);

#[derive(Default)]
struct RoomHistory {
    startup: Option<(String, HistorySnapshot)>,
    saved: HashMap<MessageKey, (Option<u64>, u64)>,
}

impl InitialHistory {
    pub(super) fn take(&self, room_id: &str) -> Option<HistorySnapshot> {
        let mut initial = self.0.lock().unwrap();
        if initial
            .startup
            .as_ref()
            .is_some_and(|(room, _)| room == room_id)
        {
            initial.startup.take().map(|(_, snapshot)| snapshot)
        } else {
            None
        }
    }

    pub(super) fn take_location(&self, key: &MessageKey) -> Option<(Option<u64>, u64)> {
        self.0.lock().unwrap().saved.remove(key)
    }
}

/// The archive can be slow or briefly unavailable. A write must not hold up
/// an already connected peer's presence, call or screen-share control.
pub(super) struct Channels {
    pub(super) control: mpsc::Sender<Event>,
    pub(super) chat: mpsc::Sender<Event>,
    pub(super) output: Receiver<Event>,
}

pub(super) fn channel(
    history: Option<HistoryService>,
    shutdown: watch::Receiver<bool>,
    initial_history: InitialHistory,
) -> Channels {
    let Some(history) = history else {
        let (control, output) = crate::event_queue::channel(shutdown, |_| None);
        return Channels {
            chat: control.clone(),
            control,
            output,
        };
    };

    let (chat, waiting) = mpsc::channel(128);
    let mut setup = Some((waiting, history, initial_history));
    let (control, output) = crate::event_queue::dispatch(move |event, ready| {
        // Establish the index and publish Ready before either source can
        // deliver a chat row to the session. Opening a failed room must not
        // leave a background writer waiting for a start signal.
        if let Event::Ready { invite, .. } = &event
            && let Some((waiting, history, initial_history)) = setup.take()
        {
            let id = invite.room_id();
            let snapshot = history
                .build_timeline(&id)
                .map_err(anyhow::Error::from_boxed);
            let mut seen = HashSet::new();
            if let Ok(startup) = &snapshot {
                seen.extend(startup.index.keys().cloned());
            }
            initial_history.0.lock().unwrap().startup = Some((id.clone(), snapshot));
            deliver(ready, &shutdown, event);
            let ready = ready.clone();
            let shutdown = shutdown.clone();
            let archive = RoomWriter {
                history,
                id,
                initial_history,
                seen,
            };
            std::thread::spawn(move || archive.run(waiting, &ready, &shutdown));
        } else {
            deliver(ready, &shutdown, event);
        }
    });
    Channels {
        control,
        chat,
        output,
    }
}

struct RoomWriter {
    history: HistoryService,
    id: String,
    initial_history: InitialHistory,
    seen: HashSet<MessageKey>,
}

impl RoomWriter {
    fn run(
        mut self,
        mut waiting: mpsc::Receiver<Event>,
        ready: &std::sync::mpsc::SyncSender<Event>,
        shutdown: &watch::Receiver<bool>,
    ) {
        while let Some(event) = waiting.blocking_recv() {
            let mut unsaved = false;
            if let Event::Message(message) = &event {
                let key = MessageKey::from(message);
                if self.seen.insert(key.clone()) {
                    let received_at = timestamp();
                    let offset = self.history.queue_message(&self.id, message, received_at);
                    self.initial_history
                        .0
                        .lock()
                        .unwrap()
                        .saved
                        .insert(key, (offset, received_at));
                    unsaved = offset.is_none();
                }
            }
            deliver(ready, shutdown, event);
            if unsaved {
                deliver(ready, shutdown, Event::Status(Notice::HistoryWritePending));
            }
        }
    }
}

#[cfg(feature = "test-support")]
pub(crate) mod tests {
    use super::*;
    use crate::{chat::ChatMessage, history::new_storage, identifiers::random_id, room::Invite};
    use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
    use std::time::Duration;

    pub(crate) fn room_messages_are_saved_before_delivery_and_replays_do_not_duplicate_history() {
        let paths =
            crate::storage::test_fixture_root().join(format!("room-events-{}", random_id()));
        std::fs::create_dir_all(&paths).unwrap();
        let history = new_storage(paths);
        let identity = iroh::SecretKey::generate();
        let own_id = identity.public().to_string();
        let invite = Invite::create(
            iroh::EndpointAddr::new(identity.public()).with_ip_addr(([127, 0, 0, 1], 40000).into()),
            URL_SAFE_NO_PAD.encode([42; 32]),
            &identity,
        )
        .unwrap();
        let room_id = invite.room_id();
        let (_stop, shutdown) = watch::channel(false);
        let initial_history = InitialHistory::default();
        let Channels {
            control: pending,
            chat,
            output: ready,
        } = channel(
            Some(Arc::new(history.clone())),
            shutdown,
            initial_history.clone(),
        );
        pending
            .blocking_send(Event::Ready {
                invite,
                own_id: own_id.clone(),
            })
            .ok()
            .unwrap();
        let message = ChatMessage {
            channel: Default::default(),
            id: random_id(),
            author: own_id,
            name: "Тест".into(),
            text: "Сообщение сохранено".into(),
            timestamp: timestamp(),
            revision: None,
            attachment: None,
            attachments: vec![],
            media: None,
            reply_to: None,
        };
        assert!(matches!(
            ready.recv_timeout(Duration::from_secs(2)),
            Ok(Event::Ready { .. })
        ));
        let paused = history.pause_appends();
        for _ in 0..2 {
            chat.blocking_send(Event::Message(message.clone()))
                .ok()
                .unwrap();
        }
        // A physical write blocked after accepting the first message must
        // not block the next roster update on the same connection.
        use campfire_application::history::{HistoryWriteState, RoomHistory};
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while history.write_state() != HistoryWriteState::Writing {
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(2));
        }
        pending
            .blocking_send(Event::Members(Vec::new()))
            .ok()
            .unwrap();
        assert!(matches!(
            ready.recv_timeout(Duration::from_secs(2)),
            Ok(Event::Members(_))
        ));
        drop(paused);
        for _ in 0..2 {
            assert!(matches!(
                ready.recv_timeout(Duration::from_secs(2)),
                Ok(Event::Message(_))
            ));
            let records = history.load(&room_id).unwrap();
            assert_eq!(records.len(), 1);
            assert_eq!(records[0].message.id, message.id);
        }
        assert!(
            initial_history
                .take(&room_id)
                .unwrap()
                .unwrap()
                .index
                .keys()
                .next()
                .is_none()
        );
    }
}
