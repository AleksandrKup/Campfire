use serde::{Deserialize, Serialize};

const MAX_IMAGE_BYTES: usize = 96 * 1024;
const MAX_ENCODED_BYTES: usize = MAX_IMAGE_BYTES.div_ceil(3) * 4;
const MAX_NAME_CHARACTERS: usize = 48;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MediaKind {
    Emoji,
    Sticker,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatMedia {
    kind: MediaKind,
    name: String,
    png: String,
}

impl ChatMedia {
    pub fn kind(&self) -> MediaKind {
        self.kind
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn has_valid_metadata(&self) -> bool {
        !self.name.trim().is_empty()
            && self.name.chars().count() <= MAX_NAME_CHARACTERS
            && !self.name.chars().any(char::is_control)
            && !self.png.is_empty()
            && self.png.len() <= MAX_ENCODED_BYTES
    }
}

fn legacy_prefix(kind: MediaKind) -> &'static str {
    match kind {
        MediaKind::Emoji => "Эмодзи «",
        MediaKind::Sticker => "Стикер «",
    }
}

/// Text sent to legacy peers and retained in existing message archives.
pub fn legacy_fallback(media: &ChatMedia) -> String {
    format!("{}{}»", legacy_prefix(media.kind()), media.name())
}

/// Recognize the compatibility caption without interpreting other message text.
pub fn is_legacy_fallback(text: &str, kind: MediaKind, name: &str) -> bool {
    text.strip_prefix(legacy_prefix(kind))
        .and_then(|text| text.strip_suffix('»'))
        == Some(name)
}
