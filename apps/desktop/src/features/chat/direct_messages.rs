#[cfg(test)]
pub(crate) use campfire_domain::chat::direct_messages::MAX_TEXT_BYTES;
use campfire_domain::chat::direct_messages::MessageError;
pub(crate) use campfire_domain::chat::direct_messages::{Delivery, Entry, Message};

pub(crate) fn compose_message(text: &str) -> Result<Message, MessageError> {
    Message::new(
        text,
        crate::identifiers::random_id(),
        crate::clock::timestamp(),
    )
}
