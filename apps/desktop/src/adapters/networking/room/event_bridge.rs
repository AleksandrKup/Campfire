use super::{Event, timestamp};
use crate::{
    chat::MessageKey,
    history::{HistoryService, timeline::Startup},
};
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex, mpsc::Receiver},
};
use tokio::sync::{mpsc, watch};

type HistorySnapshot = anyhow::Result<Startup>;
pub(crate) const HISTORY_WRITE_PENDING: &str =
    "Сообщение пока не сохранено. Campfire повторит запись.";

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

pub(super) fn channel(
    history: Option<HistoryService>,
    shutdown: watch::Receiver<bool>,
    initial_history: InitialHistory,
) -> (mpsc::Sender<Event>, Receiver<Event>) {
    let mut room_id = None;
    let mut seen = HashSet::new();
    crate::networking::event_queue::channel(shutdown, move |event| {
        match event {
            Event::Ready { invite, .. } if room_id.is_none() => {
                let id = invite.room_id();
                if let Some(history) = &history {
                    let snapshot = history
                        .build_timeline(&id)
                        .map_err(anyhow::Error::from_boxed);
                    if let Ok(startup) = &snapshot {
                        seen.extend(startup.index.keys().cloned());
                    }
                    initial_history.0.lock().unwrap().startup = Some((id.clone(), snapshot));
                }
                room_id = Some(id);
            }
            Event::Message(message)
                if let (Some(history), Some(id)) = (&history, &room_id)
                    && !seen.contains(&MessageKey::from(&*message)) =>
            {
                let received_at = timestamp();
                let offset = history.queue_message(id, message, received_at);
                let key = MessageKey::from(&*message);
                initial_history
                    .0
                    .lock()
                    .unwrap()
                    .saved
                    .insert(key.clone(), (offset, received_at));
                seen.insert(key);
                if offset.is_none() {
                    return Some(Event::Status(HISTORY_WRITE_PENDING.into()));
                }
            }
            _ => {}
        }
        None
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        chat::ChatMessage, history::HistoryStorage, identifiers::random_id,
        networking::room::Invite,
    };
    use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
    use std::time::Duration;

    #[test]
    fn room_messages_are_saved_before_delivery_and_replays_do_not_duplicate_history() {
        let paths =
            crate::storage::test_fixture_root().join(format!("room-events-{}", random_id()));
        std::fs::create_dir_all(&paths).unwrap();
        let history = HistoryStorage::new(paths);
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
        let (pending, ready) = channel(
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
            image_previews: Default::default(),
            media: None,
            reply_to: None,
        };
        for _ in 0..2 {
            pending
                .blocking_send(Event::Message(message.clone()))
                .ok()
                .unwrap();
        }
        assert!(matches!(
            ready.recv_timeout(Duration::from_secs(2)),
            Ok(Event::Ready { .. })
        ));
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
