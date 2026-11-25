use super::ChatMessage;
#[cfg(test)]
pub(crate) use campfire_domain::chat::revisions::MessageRevision;
pub(crate) use campfire_domain::chat::revisions::{MessageChange, MessageOperation};

pub(crate) fn new_message_change(
    message: &ChatMessage,
    author: &str,
    operation: MessageOperation,
) -> Result<MessageChange, campfire_domain::chat::revisions::RevisionError> {
    MessageChange::new(
        message,
        author,
        operation,
        format!("{:032x}", rand::random::<u128>()),
        crate::clock::timestamp(),
    )
}

#[cfg(test)]
mod tests;
