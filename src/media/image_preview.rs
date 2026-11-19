use image::{ImageFormat, ImageReader, Limits, RgbaImage};
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{Cursor, Read},
    path::Path,
};

const MAX_SOURCE_BYTES: u64 = 16 * 1024 * 1024;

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
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    if !matches!(reader.format(), Some(ImageFormat::Png | ImageFormat::Jpeg)) {
        return None;
    }
    let mut limits = Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(64 * 1024 * 1024);
    reader.limits(limits);
    Some(reader.decode().ok()?.thumbnail(256, 256).into_rgba8())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verifies_snapshot_before_decoding_and_limits_preview_dimensions() {
        let directory = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join(format!("preview-{}", crate::networking::room::random_id()));
        std::fs::create_dir_all(&directory).unwrap();
        let path = directory.join("image.png");
        let source = image::RgbaImage::from_pixel(640, 480, image::Rgba([30, 50, 70, 255]));
        source.save(&path).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        let checksum = format!("{:x}", Sha256::digest(&bytes));
        let preview = load(&path, bytes.len() as u64, &checksum).unwrap();
        assert_eq!((preview.width(), preview.height()), (256, 192));
        assert!(load(&path, bytes.len() as u64 + 1, &checksum).is_none());
        assert!(load(&path, MAX_SOURCE_BYTES + 1, &checksum).is_none());
        let mut corrupt = bytes.clone();
        let last = corrupt.len() - 1;
        corrupt[last] ^= 1;
        std::fs::write(&path, corrupt).unwrap();
        assert!(load(&path, bytes.len() as u64, &checksum).is_none());
        assert_eq!(std::fs::read_dir(&directory).unwrap().count(), 1);
        let jpeg = directory.join("portrait.jpg");
        image::RgbImage::from_pixel(300, 600, image::Rgb([50, 80, 120]))
            .save(&jpeg)
            .unwrap();
        let bytes = std::fs::read(&jpeg).unwrap();
        let checksum = format!("{:x}", Sha256::digest(&bytes));
        let preview = load(&jpeg, bytes.len() as u64, &checksum).unwrap();
        assert_eq!((preview.width(), preview.height()), (128, 256));
        assert_eq!(std::fs::read_dir(&directory).unwrap().count(), 2);
    }
}
