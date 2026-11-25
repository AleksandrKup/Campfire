//! Transport representations for portable chat and authenticated reply references.

pub mod replies;
pub use campfire_domain::chat::identity::MessageKey;
pub use campfire_domain::chat::{MAX_CHAT_MESSAGE_BYTES, attachments, channels};
pub type ChatMessage = campfire_domain::chat::ChatMessage<replies::ReplyReference>;

pub(crate) mod reactions {
    pub use crate::identity::valid_peer_id as valid_reaction_author;
    pub use campfire_domain::chat::reactions::ReactionChange;
    #[cfg(feature = "test-support")]
    pub use campfire_domain::chat::reactions::{ReactionBook, ReactionEmoji};
}

pub(crate) mod revisions {
    #[cfg(feature = "test-support")]
    pub use campfire_domain::chat::revisions::MessageVersion;
    pub use campfire_domain::chat::revisions::{MessageChange, MessageOperation};

    #[cfg(feature = "test-support")]
    pub fn new_message_change(
        message: &super::ChatMessage,
        author: &str,
        operation: MessageOperation,
    ) -> anyhow::Result<MessageChange> {
        MessageChange::new(
            message,
            author,
            operation,
            format!("{:032x}", rand::random::<u128>()),
            crate::clock::timestamp(),
        )
        .map_err(Into::into)
    }
}

pub mod media {
    pub use campfire_domain::chat::media::*;

    fn legacy_prefix(kind: MediaKind) -> &'static str {
        match kind {
            MediaKind::Emoji => "Эмодзи «",
            MediaKind::Sticker => "Стикер «",
        }
    }

    /// Text sent to legacy peers and retained in existing message archives.
    pub(crate) fn legacy_fallback(media: &ChatMedia) -> String {
        format!("{}{}»", legacy_prefix(media.kind()), media.name())
    }

    /// Recognize the compatibility caption without interpreting other message text.
    pub fn is_legacy_fallback(text: &str, kind: MediaKind, name: &str) -> bool {
        text.strip_prefix(legacy_prefix(kind))
            .and_then(|text| text.strip_suffix('»'))
            == Some(name)
    }

    #[cfg(feature = "test-support")]
    mod sticker_fixture {
        use base64::{Engine, engine::general_purpose::STANDARD};
        use campfire_domain::chat::media::ChatMedia;
        use image::{ImageFormat, ImageReader, Limits, RgbaImage};
        use std::io::Cursor;

        pub fn sample_sticker() -> ChatMedia {
            let bytes = include_bytes!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../assets/media/Stickers/Костёр/Огонёк с маршмеллоу.png"
            ));
            assert!(decode_png(bytes).is_some(), "valid bundled sticker");
            let media: ChatMedia = serde_json::from_value(serde_json::json!({
                "kind": "sticker",
                "name": "Огонёк с маршмеллоу",
                "png": STANDARD.encode(bytes)
            }))
            .unwrap();
            assert!(media.has_valid_metadata());
            media
        }

        fn decode_png(bytes: &[u8]) -> Option<RgbaImage> {
            let mut reader = ImageReader::with_format(Cursor::new(bytes), ImageFormat::Png);
            let mut limits = Limits::default();
            limits.max_image_width = Some(512);
            limits.max_image_height = Some(512);
            limits.max_alloc = Some(4 * 1024 * 1024);
            reader.limits(limits);
            Some(reader.decode().ok()?.into_rgba8())
        }
    }
    #[cfg(feature = "test-support")]
    pub use sticker_fixture::sample_sticker;
}
