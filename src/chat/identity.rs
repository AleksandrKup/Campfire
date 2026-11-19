use crate::networking::room::ChatMessage;
use serde::{Deserialize, Serialize};

/// A sender controls message IDs only within their authenticated identity.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub(crate) struct MessageKey {
    author: String,
    id: String,
}

impl MessageKey {
    pub(crate) fn matches(&self, message: &ChatMessage) -> bool {
        self.author == message.author && self.id == message.id
    }
}

impl From<&ChatMessage> for MessageKey {
    fn from(message: &ChatMessage) -> Self {
        Self {
            author: message.author.clone(),
            id: message.id.clone(),
        }
    }
}
