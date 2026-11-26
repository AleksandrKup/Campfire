use campfire_domain::chat::direct_messages::Message;
use campfire_domain::chat::direct_messages::MessageError;

pub fn compose_message(text: &str) -> Result<Message, MessageError> {
    Message::new(
        text,
        crate::identifiers::random_id(),
        crate::clock::timestamp(),
    )
}
