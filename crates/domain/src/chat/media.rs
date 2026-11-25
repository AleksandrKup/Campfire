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

impl MediaKind {
    fn label(self) -> &'static str {
        match self {
            Self::Emoji => "Эмодзи",
            Self::Sticker => "Стикер",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatMedia {
    kind: MediaKind,
    name: String,
    png: String,
}

impl ChatMedia {
    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn fallback(&self) -> String {
        format!("{} «{}»", self.kind.label(), self.name)
    }

    pub fn has_valid_metadata(&self) -> bool {
        !self.name.trim().is_empty()
            && self.name.chars().count() <= MAX_NAME_CHARACTERS
            && !self.name.chars().any(char::is_control)
            && !self.png.is_empty()
            && self.png.len() <= MAX_ENCODED_BYTES
    }
}
