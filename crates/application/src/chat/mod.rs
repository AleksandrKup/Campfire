//! Outbound ports for chat.

pub mod attachment_offer;
pub mod attachment_storage;
pub mod direct_messages;
pub mod drafts;
pub mod history_search;
pub mod media;
pub mod room_actions;
pub mod room_files;
pub mod room_reactions;
pub mod timeline;
pub mod unread;
pub mod web;

use campfire_domain::chat::media::ChatMedia;
pub use campfire_domain::chat::media::{MediaKind, is_legacy_fallback};
pub use campfire_domain::chat::mentions;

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

/// Tightly packed RGBA8 pixels for a decoded attachment or a web preview.
#[derive(Debug, Clone)]
pub struct ImagePixels {
    pub width: u32,
    pub height: u32,
    pub rgba: bytes::Bytes,
}
