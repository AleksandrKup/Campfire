use image::{ImageFormat, ImageReader, Limits, RgbaImage};
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{Cursor, Read},
    path::Path,
};

const MAX_SOURCE_BYTES: u64 = 64 * 1024 * 1024;

pub(crate) fn is_supported_name(name: &str) -> bool {
    Path::new(name)
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            ["png", "jpg", "jpeg"]
                .iter()
                .any(|known| extension.eq_ignore_ascii_case(known))
        })
}

/// Read the verified local file on a worker and bound the size of its display texture.
pub(crate) fn load_for_viewer(
    path: &Path,
    expected_size: u64,
    expected_sha256: &str,
) -> Option<RgbaImage> {
    load_attachment_image(path, expected_size, expected_sha256, 2048)
}

pub(crate) fn load_for_chat(
    path: &Path,
    expected_size: u64,
    expected_sha256: &str,
) -> Option<RgbaImage> {
    load_attachment_image(path, expected_size, expected_sha256, 480)
}

fn load_attachment_image(
    path: &Path,
    expected_size: u64,
    expected_sha256: &str,
    max_display_edge: u32,
) -> Option<RgbaImage> {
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
    decode_at_size(&bytes, 8192, 64 * 1024 * 1024, max_display_edge)
}

pub(crate) fn decode(bytes: &[u8], max_edge: u32, max_alloc: u64) -> Option<RgbaImage> {
    decode_at_size(bytes, max_edge, max_alloc, 256)
}

fn decode_at_size(
    bytes: &[u8],
    max_edge: u32,
    max_alloc: u64,
    display_edge: u32,
) -> Option<RgbaImage> {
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
    let edge = display_edge.min(image.width().max(image.height()));
    Some(image.thumbnail(edge, edge).into_rgba8())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verifies_snapshot_before_decoding_and_limits_preview_dimensions() {
        let directory = crate::storage::test_fixture_root()
            .join(format!("preview-{}", crate::networking::room::random_id()));
        std::fs::create_dir_all(&directory).unwrap();
        let path = directory.join("image.png");
        let source = image::RgbaImage::from_pixel(640, 480, image::Rgba([30, 50, 70, 255]));
        source.save(&path).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        let checksum = format!("{:x}", Sha256::digest(&bytes));
        let expanded = load_for_viewer(&path, bytes.len() as u64, &checksum).unwrap();
        assert_eq!(expanded.dimensions(), (640, 480));
        let inline = load_for_chat(&path, bytes.len() as u64, &checksum).unwrap();
        assert_eq!(inline.dimensions(), (480, 360));
        assert!(load_for_viewer(&path, bytes.len() as u64 + 1, &checksum).is_none());
        assert!(load_for_viewer(&path, MAX_SOURCE_BYTES + 1, &checksum).is_none());
        let mut corrupt = bytes.clone();
        let last = corrupt.len() - 1;
        corrupt[last] ^= 1;
        std::fs::write(&path, corrupt).unwrap();
        assert!(load_for_viewer(&path, bytes.len() as u64, &checksum).is_none());
        assert_eq!(std::fs::read_dir(&directory).unwrap().count(), 1);
        let jpeg = directory.join("portrait.jpg");
        image::RgbImage::from_pixel(300, 600, image::Rgb([50, 80, 120]))
            .save(&jpeg)
            .unwrap();
        let bytes = std::fs::read(&jpeg).unwrap();
        let checksum = format!("{:x}", Sha256::digest(&bytes));
        let preview = load_for_viewer(&jpeg, bytes.len() as u64, &checksum).unwrap();
        assert_eq!(preview.dimensions(), (300, 600));
        assert_eq!(std::fs::read_dir(&directory).unwrap().count(), 2);
    }
}
