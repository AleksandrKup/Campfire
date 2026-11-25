#[cfg(test)]
pub(crate) use campfire_infrastructure::attachment_preview::{
    MAX_SOURCE_BYTES, decode_attachment_thumbnail,
};
pub(crate) use campfire_infrastructure::attachment_preview::{
    encode_thumbnail, is_supported_name, load,
};

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};

    #[test]
    fn verifies_snapshot_before_decoding_and_limits_preview_dimensions() {
        let directory = crate::storage::test_fixture_root()
            .join(format!("preview-{}", crate::identifiers::random_id()));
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
