use super::{ContactEndpoint, EndpointId, Event, Friend, protocol};
use crate::profile_presence::ProfilePresence;
use anyhow::{Context, Result};
use campfire_application::chat::direct_messages::{History, deliver};
use campfire_domain::chat::direct_messages::{Delivery, Entry, Message};
use std::sync::Arc;
use tokio::sync::mpsc;

pub enum DirectEvent {
    History {
        contact: EndpointId,
        entries: Result<Vec<Entry>>,
    },
    Received {
        contact: EndpointId,
        entry: Entry,
    },
    Sent {
        contact: EndpointId,
        entry: Result<Entry>,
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
                .context("direct message history task failed")
                .and_then(|result| result.map_err(anyhow::Error::from_boxed))
        } else {
            Err(anyhow::anyhow!(
                "direct message history requires an authorized friend"
            ))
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
            Some(friend) => deliver_text(&endpoint, history, &friend, message, presence).await,
            None => Err(anyhow::anyhow!(
                "direct message delivery requires an authorized friend"
            )),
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
    .context("incoming direct message history task failed")?
}

#[cfg(feature = "test-support")]
pub(crate) mod tests;

async fn persist(history: Arc<dyn History>, contact: EndpointId, entry: Entry) -> Result<Entry> {
    tokio::task::spawn_blocking(move || history.record(contact.as_bytes(), entry))
        .await
        .context("outgoing direct message history task failed")?
        .map(|(entry, _)| entry)
        .map_err(anyhow::Error::from_boxed)
}
