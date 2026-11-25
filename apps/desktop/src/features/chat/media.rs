#[cfg(test)]
use base64::{Engine, engine::general_purpose::STANDARD};
#[cfg(test)]
use image::{ImageFormat, ImageReader, Limits, RgbaImage};
use serde::{Deserialize, Serialize};
#[cfg(test)]
use std::{
    fs::File,
    io::{Cursor, Read},
    path::Path,
};

const MAX_IMAGE_BYTES: usize = 96 * 1024;
const MAX_ENCODED_BYTES: usize = MAX_IMAGE_BYTES.div_ceil(3) * 4;
pub(crate) const MAX_NAME_CHARACTERS: usize = 48;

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

    #[cfg(test)]
    pub(crate) fn sample_sticker() -> Self {
        Self::from_png(
            MediaKind::Sticker,
            "Огонёк с маршмеллоу",
            include_bytes!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../assets/media/Stickers/Костёр/Огонёк с маршмеллоу.png"
            )),
        )
        .expect("valid bundled sticker")
    }

    #[cfg(test)]
    pub(crate) fn from_png(kind: MediaKind, name: &str, bytes: &[u8]) -> Option<Self> {
        if bytes.len() > MAX_IMAGE_BYTES {
            return None;
        }
        let media = Self {
            kind,
            name: name.to_owned(),
            png: STANDARD.encode(bytes),
        };
        if !media.has_valid_metadata() {
            return None;
        }
        decode_png(bytes)?;
        Some(media)
    }

    #[cfg(test)]
    pub(crate) fn kind(&self) -> MediaKind {
        self.kind
    }

    #[cfg(test)]
    pub(crate) fn rgba(&self) -> Option<RgbaImage> {
        if !self.has_valid_metadata() {
            return None;
        }
        let bytes = STANDARD.decode(&self.png).ok()?;
        decode_png(&bytes)
    }
}

#[cfg(test)]
pub(crate) fn decode_png(bytes: &[u8]) -> Option<RgbaImage> {
    let mut reader = ImageReader::with_format(Cursor::new(bytes), ImageFormat::Png);
    let mut limits = Limits::default();
    limits.max_image_width = Some(512);
    limits.max_image_height = Some(512);
    limits.max_alloc = Some(4 * 1024 * 1024);
    reader.limits(limits);
    Some(reader.decode().ok()?.into_rgba8())
}

#[cfg(test)]
pub(crate) fn read_png(path: &Path) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    File::open(path)
        .ok()?
        .take((MAX_IMAGE_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() <= MAX_IMAGE_BYTES).then_some(bytes)
}
