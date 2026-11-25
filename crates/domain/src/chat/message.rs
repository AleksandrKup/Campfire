use super::attachments::{Attachment, MAX_ATTACHMENTS, valid_metadata};
use serde::{Deserialize, Serialize};

pub const MAX_CHAT_MESSAGE_BYTES: usize = 16_384;

#[derive(Clone, Debug, Serialize, Deserialize)]
/// A message shared by the archive and room use cases. The boundary supplies
/// the reply representation so deserialization can validate its peer identity.
#[serde(bound(deserialize = "Reply: Deserialize<'de>"))]
pub struct ChatMessage<Reply> {
    #[serde(
        default,
        skip_serializing_if = "crate::chat::channels::TextChannel::is_general"
    )]
    pub channel: crate::chat::channels::TextChannel,
    pub id: String,
    pub author: String,
    pub name: String,
    pub text: String,
    pub timestamp: u64,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::chat::revisions::read_revision"
    )]
    pub revision: Option<crate::chat::revisions::MessageRevision>,
    #[serde(default)]
    pub attachment: Option<Attachment>,
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "crate::chat::attachments::read_attachments"
    )]
    pub attachments: Vec<Attachment>,
    #[serde(
        default,
        skip_serializing_if = "std::collections::BTreeMap::is_empty",
        deserialize_with = "crate::chat::image_previews::read"
    )]
    pub image_previews: crate::chat::image_previews::ImagePreviews,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media: Option<crate::chat::media::ChatMedia>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "read_reference"
    )]
    pub reply_to: Option<Reply>,
}

fn read_reference<'de, Reply: Deserialize<'de>, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Reply>, D::Error> {
    // A bad legacy reply must not make the surrounding message unreadable.
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Reference<Reply> {
        Valid(Reply),
        Invalid(serde::de::IgnoredAny),
    }
    match Reference::deserialize(deserializer)? {
        Reference::Valid(reply) => Ok(Some(reply)),
        Reference::Invalid(_) => Ok(None),
    }
}

impl<Reply> ChatMessage<Reply> {
    pub fn files(&self) -> impl Iterator<Item = &Attachment> {
        self.attachment.iter().chain(self.attachments.iter())
    }

    pub fn has_files(&self) -> bool {
        self.attachment.is_some() || !self.attachments.is_empty()
    }

    pub fn valid_files(&self) -> bool {
        let mut identifiers = std::collections::HashSet::new();
        self.files().count() <= MAX_ATTACHMENTS
            && self
                .files()
                .all(|attachment| valid_metadata(attachment) && identifiers.insert(&attachment.id))
    }

    pub fn file_names(&self) -> String {
        self.files()
            .map(|file| file.name.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    }
}
