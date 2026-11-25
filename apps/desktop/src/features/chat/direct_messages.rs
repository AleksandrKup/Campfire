use campfire_domain::chat::direct_messages::Message;
use campfire_domain::chat::direct_messages::MessageError;
#[cfg(test)]
pub(crate) use campfire_domain::chat::direct_messages::{Delivery, Entry};

pub(crate) fn compose_message(text: &str) -> Result<Message, MessageError> {
    Message::new(
        text,
        crate::identifiers::random_id(),
        crate::clock::timestamp(),
    )
}
