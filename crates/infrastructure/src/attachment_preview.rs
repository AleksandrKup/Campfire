//! Verified local attachment previews and the thumbnail codec.
#[cfg(any(test, feature = "test-support"))]
use base64::{Engine, engine::general_purpose::STANDARD};
#[cfg(any(test, feature = "test-support"))]
use campfire_domain::chat::image_previews::MAX_ENCODED_BYTES;
use campfire_domain::chat::image_previews::MAX_THUMBNAIL_BYTES;
use image::{ImageFormat, ImageReader, Limits, RgbaImage};
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{Cursor, Read},
    path::Path,
};

pub const MAX_SOURCE_BYTES: u64 = 16 * 1024 * 1024;

pub fn is_supported_name(name: &str) -> bool {
    Path::new(name)
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            ["png", "jpg", "jpeg"]
                .iter()
                .any(|known| extension.eq_ignore_ascii_case(known))
        })
}

/// Read a verified, bounded snapshot. Call on a worker; previews stay in memory.
pub fn load(path: &Path, expected_size: u64, expected_sha256: &str) -> Option<RgbaImage> {
    if expected_size == 0
        || expected_size > MAX_SOURCE_BYTES
        || expected_sha256.len() != 64
        || !expected_sha256.bytes().all(|byte| byte.is_ascii_hexdigit())
    {
        return None;
    }
    let file = File::open(path).ok()?;
    if file.metadata().ok()?.len() != expected_size {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(expected_size + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() as u64 != expected_size
        || !format!("{:x}", Sha256::digest(&bytes)).eq_ignore_ascii_case(expected_sha256)
    {
        return None;
    }
    decode(&bytes, 8192, 64 * 1024 * 1024)
}

pub fn encode_thumbnail(image: RgbaImage) -> Option<Vec<u8>> {
    let image = image::DynamicImage::ImageRgba8(image);
    for edge in [192, 144, 96] {
        let edge = edge.min(image.width().max(image.height()));
        let thumbnail = image.thumbnail(edge, edge).into_rgb8();
        let mut jpeg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 75)
            .encode_image(&thumbnail)
            .ok()?;
        if jpeg.len() <= MAX_THUMBNAIL_BYTES {
            return Some(jpeg);
        }
    }
    None
}

#[cfg(any(test, feature = "test-support"))]
pub fn decode_attachment_thumbnail(encoded: &str) -> Option<RgbaImage> {
    if encoded.len() > MAX_ENCODED_BYTES {
        return None;
    }
    let bytes = STANDARD.decode(encoded).ok()?;
    decode(&bytes, 192, 1024 * 1024)
}

fn decode(bytes: &[u8], max_edge: u32, max_alloc: u64) -> Option<RgbaImage> {
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    if !matches!(reader.format(), Some(ImageFormat::Png | ImageFormat::Jpeg)) {
        return None;
    }
    let mut limits = Limits::default();
    limits.max_image_width = Some(max_edge);
    limits.max_image_height = Some(max_edge);
    limits.max_alloc = Some(max_alloc);
    reader.limits(limits);
    let image = reader.decode().ok()?;
    let edge = 256.min(image.width().max(image.height()));
    Some(image.thumbnail(edge, edge).into_rgba8())
}
