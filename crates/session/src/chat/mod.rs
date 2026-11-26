pub mod direct_messages;
pub mod identity;
pub mod mentions;
pub mod reactions;
pub mod revisions;
pub use campfire_networking::chat::{
    ChatMessage, MAX_CHAT_MESSAGE_BYTES, MessageKey, attachments, replies,
};
pub use identity::valid_message_key;

#[cfg(feature = "test-support")]
#[doc(hidden)]
pub mod test_support;
