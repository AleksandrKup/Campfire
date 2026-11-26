pub(crate) mod attachments;
#[cfg(test)]
pub(crate) mod channels;
pub(crate) mod direct_messages;
mod identity;

pub(crate) mod mentions;
#[cfg(test)]
mod pins;
pub(crate) mod reactions;
pub(crate) use campfire_networking::chat::replies;
pub(crate) mod revisions;

pub(crate) use campfire_domain::chat::MAX_CHAT_MESSAGE_BYTES;
pub(crate) use campfire_networking::chat::ChatMessage;
pub(crate) use identity::{MessageKey, valid_message_key};
