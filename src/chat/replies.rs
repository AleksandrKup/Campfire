use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplyReference {
    author: String,
    message_id: String,
}

impl ReplyReference {
    pub fn new(author: &str, message_id: &str) -> Self {
        Self {
            author: author.to_owned(),
            message_id: message_id.to_owned(),
        }
    }

    pub fn is_valid(&self) -> bool {
        self.author.len() <= 64
            && self.author.parse::<iroh::EndpointId>().is_ok()
            && crate::networking::files::valid_id(&self.message_id)
    }

    pub fn key(&self) -> (&str, &str) {
        (&self.author, &self.message_id)
    }

    pub fn points_to(&self, author: &str, message_id: &str) -> bool {
        self.key() == (author, message_id)
    }
}

pub fn read_reference<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<ReplyReference>, D::Error> {
    let value = serde_json::Value::deserialize(deserializer)?;
    Ok(serde_json::from_value::<ReplyReference>(value)
        .ok()
        .filter(ReplyReference::is_valid))
}
