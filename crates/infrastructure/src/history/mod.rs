//! Adapters for persisted chat history.

mod direct_messages;
pub mod rooms;

pub use direct_messages::JsonHistory;

#[cfg(feature = "test-support")]
#[doc(hidden)]
pub use direct_messages::test_support::receipts_survive_reload_and_incoming_and_outgoing_ids_are_independent;
