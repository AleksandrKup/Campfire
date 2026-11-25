pub use crate::history::HistoryError;
use campfire_domain::chat::direct_messages::{Delivery, Entry, Message};
use std::future::Future;

pub type ContactId = [u8; 32];

/// Persist delivery state and history for authenticated contacts.
pub trait History: Send + Sync {
    fn load(&self, contact: &ContactId) -> Result<Vec<Entry>, HistoryError>;

    /// Return the stored entry and whether it changed.
    fn record(&self, contact: &ContactId, entry: Entry) -> Result<(Entry, bool), HistoryError>;
}

/// Deliver through an authenticated contact and an off-thread history adapter.
/// A missing receipt or failed confirmation write leaves the durable entry pending.
pub async fn deliver<E, RecordFuture, ExchangeFuture>(
    message: Message,
    mut record: impl FnMut(Entry) -> RecordFuture,
    exchange: impl FnOnce(Message) -> ExchangeFuture,
) -> Result<Entry, E>
where
    RecordFuture: Future<Output = Result<Entry, E>>,
    ExchangeFuture: Future<Output = Option<String>>,
{
    let pending = record(Entry {
        message,
        delivery: Delivery::Pending,
    })
    .await?;
    if pending.delivery == Delivery::Delivered {
        return Ok(pending);
    }

    let receipt = exchange(pending.message.clone()).await;
    if receipt.as_deref() != Some(pending.message.id.as_str()) {
        return Ok(pending);
    }

    Ok(record(Entry {
        message: pending.message.clone(),
        delivery: Delivery::Delivered,
    })
    .await
    .unwrap_or(pending))
}
