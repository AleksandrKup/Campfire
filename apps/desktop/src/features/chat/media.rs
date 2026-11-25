#[cfg(test)]
use base64::{Engine, engine::general_purpose::STANDARD};
#[cfg(test)]
use image::{ImageFormat, ImageReader, Limits, RgbaImage};
#[cfg(test)]
use std::io::Cursor;

pub(crate) use campfire_domain::chat::media::ChatMedia;

#[cfg(test)]
pub(crate) fn sample_sticker() -> ChatMedia {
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

#[cfg(test)]
fn decode_png(bytes: &[u8]) -> Option<RgbaImage> {
    let mut reader = ImageReader::with_format(Cursor::new(bytes), ImageFormat::Png);
    let mut limits = Limits::default();
    limits.max_image_width = Some(512);
    limits.max_image_height = Some(512);
    limits.max_alloc = Some(4 * 1024 * 1024);
    reader.limits(limits);
    Some(reader.decode().ok()?.into_rgba8())
}
