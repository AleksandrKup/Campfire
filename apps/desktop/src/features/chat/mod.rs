pub(crate) mod attachments;
pub(crate) mod channels;
pub(crate) mod direct_messages;
mod identity;
pub(crate) mod media;
pub(crate) mod mentions;
pub(crate) mod pins;
pub(crate) mod reactions;
pub(crate) mod replies;
pub(crate) mod revisions;

pub(crate) use campfire_domain::chat::{MAX_CHAT_MESSAGE_BYTES, image_previews};
pub(crate) use identity::{MessageKey, valid_message_key};
pub(crate) type ChatMessage = campfire_domain::chat::ChatMessage<replies::ReplyReference>;
