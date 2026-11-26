//! Outbound ports for chat.

pub mod attachment_offer;
pub mod attachment_storage;
pub mod direct_messages;
pub mod drafts;
pub mod history_search;
pub mod room_actions;
pub mod room_files;
pub mod room_reactions;

use campfire_domain::chat::media::ChatMedia;
pub use campfire_domain::chat::media::{MediaKind, is_legacy_fallback};

/// Metadata for a message preview. The image payload remains in the archive.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MediaPreview {
    pub kind: MediaKind,
    pub name: String,
}

impl From<&ChatMedia> for MediaPreview {
    fn from(media: &ChatMedia) -> Self {
        Self {
            kind: media.kind(),
            name: media.name().to_owned(),
        }
    }
}
