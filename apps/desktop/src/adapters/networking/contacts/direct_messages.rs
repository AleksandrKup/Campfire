use super::{ContactEndpoint, EndpointId, Event, Friend, protocol};
use crate::{
    chat::direct_messages::{Delivery, Entry, Message},
    profile_presence::ProfilePresence,
};
use anyhow::{Context, Result};
use campfire_application::chat::direct_messages::{History, deliver};
use std::sync::Arc;
use tokio::sync::mpsc;

pub(crate) enum DirectEvent {
    History {
        contact: EndpointId,
        entries: Result<Vec<Entry>, String>,
    },
    Received {
        contact: EndpointId,
        entry: Entry,
    },
    Sent {
        contact: EndpointId,
        entry: Result<Entry, String>,
    },
}

pub(super) fn read_history(
    history: Arc<dyn History>,
    contact: EndpointId,
    authorized: bool,
    events: mpsc::Sender<Event>,
) {
    tokio::spawn(async move {
        let entries = if authorized {
            tokio::task::spawn_blocking(move || history.load(contact.as_bytes()))
                .await
                .map_err(|_| "Не удалось прочитать личную переписку".into())
                .and_then(|result| result.map_err(|error| error.to_string()))
        } else {
            Err("Личная переписка доступна только с друзьями".into())
        };
        let _ = events
            .send(Event::Direct(DirectEvent::History { contact, entries }))
            .await;
    });
}

pub(super) fn send_text(
    endpoint: ContactEndpoint,
    history: Arc<dyn History>,
    contact: EndpointId,
    recipient: Option<Friend>,
    message: Message,
    presence: ProfilePresence,
    events: mpsc::Sender<Event>,
) {
    tokio::spawn(async move {
        let entry = match recipient {
            Some(friend) => deliver_text(&endpoint, history, &friend, message, presence)
                .await
                .map_err(|error| error.to_string()),
            None => Err("Личная переписка доступна только с друзьями".into()),
        };
        let _ = events
            .send(Event::Direct(DirectEvent::Sent { contact, entry }))
            .await;
    });
}

async fn deliver_text(
    endpoint: &ContactEndpoint,
    history: Arc<dyn History>,
    friend: &Friend,
    message: Message,
    presence: ProfilePresence,
) -> Result<Entry> {
    let contact = friend.address.id;
    deliver(
        message,
        |entry| persist(history.clone(), contact, entry),
        |message| async move {
            protocol::exchange_contact_message_with_profile(
                endpoint,
                friend,
                protocol::ContactMessage::DirectText(message),
                None,
                presence,
            )
            .await
            .ok()
            .and_then(|reply| reply.direct_receipt)
        },
    )
    .await
}

pub(super) async fn receive_text(
    history: Arc<dyn History>,
    contact: EndpointId,
    message: Message,
    events: &mpsc::Sender<Event>,
) -> Result<()> {
    let event_slot = events.clone().reserve_owned().await?;
    tokio::task::spawn_blocking(move || {
        let (entry, changed) = history
            .record(
                contact.as_bytes(),
                Entry {
                    message,
                    delivery: Delivery::Received,
                },
            )
            .map_err(anyhow::Error::from_boxed)?;
        if changed {
            event_slot.send(Event::Direct(DirectEvent::Received { contact, entry }));
        }
        Ok(())
    })
    .await
    .context("Не удалось сохранить личную переписку")?
}

#[cfg(test)]
mod tests;

async fn persist(history: Arc<dyn History>, contact: EndpointId, entry: Entry) -> Result<Entry> {
    tokio::task::spawn_blocking(move || history.record(contact.as_bytes(), entry))
        .await
        .context("Не удалось сохранить личную переписку")?
        .map(|(entry, _)| entry)
        .map_err(anyhow::Error::from_boxed)
}
