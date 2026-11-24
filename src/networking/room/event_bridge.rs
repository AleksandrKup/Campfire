use super::{Event, timestamp};
use crate::{
    chat::MessageKey,
    history::{HistoryRecord, HistoryStorage},
};
use std::{
    collections::HashSet,
    sync::{Arc, Mutex, mpsc::Receiver},
};
use tokio::sync::{mpsc, watch};

type HistorySnapshot = anyhow::Result<Vec<HistoryRecord>>;

#[derive(Clone, Default)]
pub(super) struct InitialHistory(Arc<Mutex<Option<(String, HistorySnapshot)>>>);

impl InitialHistory {
    pub(super) fn take(&self, room_id: &str) -> Option<HistorySnapshot> {
        let mut initial = self.0.lock().unwrap();
        if initial.as_ref().is_some_and(|(room, _)| room == room_id) {
            initial.take().map(|(_, snapshot)| snapshot)
        } else {
            None
        }
    }
}

pub(super) fn channel(
    history: Option<HistoryStorage>,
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
                    let snapshot = history.load(&id);
                    if let Ok(records) = &snapshot {
                        seen.extend(
                            records
                                .iter()
                                .map(|record| MessageKey::from(&record.message)),
                        );
                    }
                    *initial_history.0.lock().unwrap() = Some((id.clone(), snapshot));
                }
                room_id = Some(id);
            }
            Event::Message(message)
                if let (Some(history), Some(id)) = (&history, &room_id)
                    && !seen.contains(&MessageKey::from(&*message)) =>
            {
                if let Err(error) = history.append(id, message, timestamp()) {
                    eprintln!("history: {error:#}");
                    return Some(Event::Status("Не удалось сохранить сообщение".into()));
                }
                seen.insert(MessageKey::from(&*message));
            }
            _ => {}
        }
        None
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::networking::room::{ChatMessage, Invite, random_id};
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
        let (pending, ready) = channel(Some(history.clone()), shutdown, initial_history.clone());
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
        assert!(initial_history.take(&room_id).unwrap().unwrap().is_empty());
    }
}
