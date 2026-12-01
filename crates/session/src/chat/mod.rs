pub mod mentions;
pub mod reactions;
pub mod revisions;
pub use campfire_networking::chat::{
    ChatMessage, MAX_CHAT_MESSAGE_BYTES, MessageKey, attachments, replies,
};

#[cfg(feature = "test-support")]
#[doc(hidden)]
pub mod test_support;
