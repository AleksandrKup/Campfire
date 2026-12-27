use super::{ChatMessage, valid_id};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// A sender controls message IDs only within their authenticated identity.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct MessageKey(Arc<Identity>);

// The journal row, its reverse lookup, the active session and the replay
// filter all refer to the same immutable identity. Keep the two fields in
// the existing wire format, but share their allocation across the indexes.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename = "MessageKey")]
struct Identity {
    author: Box<str>,
    id: Box<str>,
}

impl MessageKey {
    pub fn from_parts(author: &str, id: &str) -> Self {
        Self(Arc::new(Identity {
            author: author.into(),
            id: id.into(),
        }))
    }

    pub fn author(&self) -> &str {
        &self.0.author
    }

    pub fn id(&self) -> &str {
        &self.0.id
    }

    /// Check the message ID and delegate validation of the author's transport identity.
    pub fn is_valid(&self, valid_author: impl FnOnce(&str) -> bool) -> bool {
        self.author().len() <= 64 && valid_author(self.author()) && valid_id(self.id())
    }

    pub fn matches_id(&self, author: &str, id: &str) -> bool {
        self.author() == author && self.id() == id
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
