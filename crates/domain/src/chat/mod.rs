//! Rules and data shared by chat use cases.

pub mod attachments;
pub mod channels;
pub mod direct_messages;
pub mod identity;
pub mod image_previews;
pub mod media;
mod message;
pub mod reactions;
pub mod read_markers;
pub mod revisions;

pub use message::{ChatMessage, MAX_CHAT_MESSAGE_BYTES};
pub mod retention;

pub fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
}
