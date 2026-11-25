use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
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
            && campfire_domain::chat::valid_id(&self.message_id)
    }

    pub fn key(&self) -> (&str, &str) {
        (&self.author, &self.message_id)
    }

    pub fn points_to(&self, author: &str, message_id: &str) -> bool {
        self.key() == (author, message_id)
    }
}

impl<'de> Deserialize<'de> for ReplyReference {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct WireReference {
            author: String,
            message_id: String,
        }
        let wire = WireReference::deserialize(deserializer)?;
        let reference = Self {
            author: wire.author,
            message_id: wire.message_id,
        };
        if !reference.is_valid() {
            return Err(serde::de::Error::custom("invalid reply reference"));
        }
        Ok(reference)
    }
}
