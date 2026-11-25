pub use crate::history::HistoryError;
use campfire_domain::chat::direct_messages::Entry;

pub type ContactId = [u8; 32];

/// Persist delivery state and history for authenticated contacts.
pub trait History: Send + Sync {
    fn load(&self, contact: &ContactId) -> Result<Vec<Entry>, HistoryError>;

    /// Return the stored entry and whether it changed.
    fn record(&self, contact: &ContactId, entry: Entry) -> Result<(Entry, bool), HistoryError>;
}
