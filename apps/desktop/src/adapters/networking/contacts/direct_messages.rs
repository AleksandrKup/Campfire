use super::{ContactEndpoint, EndpointId, Event, Friend, protocol};
use crate::{
    chat::direct_messages::{Delivery, Entry, Message},
    profile_presence::ProfilePresence,
};
use anyhow::{Context, Result};
use campfire_application::chat::direct_messages::History;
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
        #[cfg(test)]
        message_id: String,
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
        #[cfg(test)]
        let message_id = message.id.clone();
        let entry = match recipient {
            Some(friend) => deliver_text(&endpoint, history, &friend, message, presence)
                .await
                .map_err(|error| error.to_string()),
            None => Err("Личная переписка доступна только с друзьями".into()),
        };
        let _ = events
            .send(Event::Direct(DirectEvent::Sent {
                contact,
                #[cfg(test)]
                message_id,
                entry,
            }))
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
    let (pending, _) = persist(history.clone(), contact, message, Delivery::Pending).await?;
    if pending.delivery == Delivery::Delivered {
        return Ok(pending);
    }
    let reply = protocol::exchange_contact_message_with_profile(
        endpoint,
        friend,
        protocol::ContactMessage::DirectText(pending.message.clone()),
        None,
        presence,
    )
    .await;
    if !reply.is_ok_and(|reply| reply.direct_receipt.as_deref() == Some(&pending.message.id)) {
        return Ok(pending);
    }
    Ok(persist(
        history,
        contact,
        pending.message.clone(),
        Delivery::Delivered,
    )
    .await
    .map_or(pending, |(delivered, _)| delivered))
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

async fn persist(
    history: Arc<dyn History>,
    contact: EndpointId,
    message: Message,
    delivery: Delivery,
) -> Result<(Entry, bool)> {
    tokio::task::spawn_blocking(move || {
        history.record(contact.as_bytes(), Entry { message, delivery })
    })
    .await
    .context("Не удалось сохранить личную переписку")?
    .map_err(anyhow::Error::from_boxed)
}
