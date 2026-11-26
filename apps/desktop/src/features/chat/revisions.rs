use super::ChatMessage;
use campfire_domain::chat::revisions::MessageRevision;
pub(crate) use campfire_session::chat::revisions::{MessageOperation, new_message_change};

#[cfg(test)]
mod tests;
