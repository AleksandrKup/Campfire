use super::attachments::Attachment;
use serde::{Deserialize, Serialize};

pub(crate) const MAX_CHAT_MESSAGE_BYTES: usize = 16_384;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct ChatMessage {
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
    pub(crate) revision: Option<crate::chat::revisions::MessageRevision>,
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
    pub(crate) image_previews: crate::chat::image_previews::ImagePreviews,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media: Option<crate::chat::media::ChatMedia>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::chat::replies::read_reference"
    )]
    pub reply_to: Option<crate::chat::replies::ReplyReference>,
}
