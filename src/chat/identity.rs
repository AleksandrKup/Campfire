use crate::networking::room::ChatMessage;
use serde::{Deserialize, Serialize};

/// A sender controls message IDs only within their authenticated identity.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub(crate) struct MessageKey {
    author: String,
    id: String,
}

impl MessageKey {
    pub(crate) fn from_parts(author: &str, id: &str) -> Self {
        Self {
            author: author.into(),
            id: id.into(),
        }
    }
    pub(crate) fn author(&self) -> &str {
        &self.author
    }
    pub(crate) fn id(&self) -> &str {
        &self.id
    }
    pub(crate) fn is_valid(&self) -> bool {
        self.author.len() <= 64
            && self.author.parse::<iroh::EndpointId>().is_ok()
            && crate::networking::files::valid_id(&self.id)
    }
    pub(crate) fn matches_id(&self, author: &str, id: &str) -> bool {
        self.author == author && self.id == id
    }
    pub(crate) fn matches(&self, message: &ChatMessage) -> bool {
        self.matches_id(&message.author, &message.id)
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
