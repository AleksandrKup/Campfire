use super::{ChatMessage, valid_id};
use serde::{Deserialize, Serialize};

/// A sender controls message IDs only within their authenticated identity.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct MessageKey {
    author: String,
    id: String,
}

impl MessageKey {
    pub fn from_parts(author: &str, id: &str) -> Self {
        Self {
            author: author.into(),
            id: id.into(),
        }
    }

    pub fn author(&self) -> &str {
        &self.author
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    /// Check the message ID and delegate validation of the author's transport identity.
    pub fn is_valid(&self, valid_author: impl FnOnce(&str) -> bool) -> bool {
        self.author.len() <= 64 && valid_author(&self.author) && valid_id(&self.id)
    }

    pub fn matches_id(&self, author: &str, id: &str) -> bool {
        self.author == author && self.id == id
    }

    pub fn matches<Reply>(&self, message: &ChatMessage<Reply>) -> bool {
        self.matches_id(&message.author, &message.id)
    }
}

impl<Reply> From<&ChatMessage<Reply>> for MessageKey {
    fn from(message: &ChatMessage<Reply>) -> Self {
        Self::from_parts(&message.author, &message.id)
    }
}
