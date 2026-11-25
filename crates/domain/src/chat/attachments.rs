use super::valid_id;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Attachment {
    pub id: String,
    pub name: String,
    pub size: u64,
    pub sha256: String,
}

pub const MAX_ATTACHMENTS: usize = 32;

pub fn valid_metadata(attachment: &Attachment) -> bool {
    valid_id(&attachment.id)
        && !attachment.name.is_empty()
        && attachment.name.len() < 1024
        && attachment.sha256.len() == 64
        && attachment
            .sha256
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit())
}

pub fn read_attachments<'de, Deserializer: serde::Deserializer<'de>>(
    deserializer: Deserializer,
) -> Result<Vec<Attachment>, Deserializer::Error> {
    let attachments = Vec::<Attachment>::deserialize(deserializer)?;
    let mut identifiers = std::collections::HashSet::new();
    if attachments.len() > MAX_ATTACHMENTS
        || attachments
            .iter()
            .any(|attachment| !valid_metadata(attachment) || !identifiers.insert(&attachment.id))
    {
        return Err(serde::de::Error::custom("invalid message attachment list"));
    }
    Ok(attachments)
}
