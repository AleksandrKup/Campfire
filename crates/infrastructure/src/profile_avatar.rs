//! Validated PNG representation shared by portable profiles and peer avatars.

use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use image::{
    DynamicImage, ExtendedColorType, ImageDecoder, ImageEncoder, ImageFormat, ImageReader, Limits,
    RgbaImage, codecs::png::PngEncoder, imageops::FilterType,
};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{BufReader, Cursor, Read},
    path::Path,
    sync::Arc,
};

const SIDE: u32 = 96;
pub const MAX_PNG_BYTES: usize = 40 * 1024;
const MAX_INPUT_BYTES: u64 = 16 * 1024 * 1024;
pub type AvatarDigest = [u8; 32];

/// A validated square PNG, serialized to the existing Base64 profile format.
#[derive(Clone, PartialEq, Eq)]
pub struct ProfileAvatar {
    digest: AvatarDigest,
    png: Arc<[u8]>,
}

impl ProfileAvatar {
    /// Import a local PNG or JPEG and normalize it to the profile avatar size.
    pub fn import(path: &Path) -> Result<Self> {
        let file = File::open(path).context("Не удалось открыть изображение")?;
        let mut bytes = Vec::new();
        BufReader::new(file)
            .take(MAX_INPUT_BYTES + 1)
            .read_to_end(&mut bytes)
            .context("Не удалось прочитать изображение")?;
        ensure!(
            bytes.len() as u64 <= MAX_INPUT_BYTES,
            "Выберите изображение размером до 16 МБ"
        );
        Self::from_image(bytes)
    }

    fn from_image(bytes: Vec<u8>) -> Result<Self> {
        let mut reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
        ensure!(
            matches!(reader.format(), Some(ImageFormat::Png | ImageFormat::Jpeg)),
            "Выберите изображение PNG или JPEG"
        );
        let mut limits = Limits::default();
        limits.max_image_width = Some(8192);
        limits.max_image_height = Some(8192);
        limits.max_alloc = Some(64 * 1024 * 1024);
        reader.limits(limits);
        let mut decoder = reader
            .into_decoder()
            .context("Не удалось открыть изображение PNG или JPEG")?;
        let orientation = decoder.orientation()?;
        let mut image =
            DynamicImage::from_decoder(decoder).context("Не удалось прочитать изображение")?;
        image.apply_orientation(orientation);
        let (width, height) = (image.width(), image.height());
        let square = width.min(height);
        let avatar = image
            .crop_imm((width - square) / 2, (height - square) / 2, square, square)
            .resize_exact(SIDE, SIDE, FilterType::Lanczos3)
            .into_rgba8();
        let mut png = Vec::new();
        PngEncoder::new(&mut png).write_image(
            avatar.as_raw(),
            SIDE,
            SIDE,
            ExtendedColorType::Rgba8,
        )?;
        Self::from_png(png)
    }

    /// Validate an encoded PNG from an existing profile or a peer.
    pub fn from_png(png: Vec<u8>) -> Result<Self> {
        ensure!(
            !png.is_empty() && png.len() <= MAX_PNG_BYTES,
            "Некорректный размер аватара"
        );
        decode_png(&png).context("Некорректное изображение аватара")?;
        Ok(Self {
            digest: Sha256::digest(&png).into(),
            png: png.into(),
        })
    }

    /// SHA-256 of the exact PNG bytes sent to peers.
    pub fn digest(&self) -> AvatarDigest {
        self.digest
    }

    pub fn png(&self) -> &[u8] {
        &self.png
    }

    /// Decode packed RGBA for presentation through the Application contract.
    pub fn display_avatar(&self) -> Option<campfire_application::profile::Avatar> {
        let pixels = decode_png(&self.png)?;
        Some(campfire_application::profile::Avatar {
            width: pixels.width(),
            height: pixels.height(),
            rgba: pixels.into_raw().into(),
        })
    }

    #[cfg(test)]
    fn rgba(&self) -> Option<RgbaImage> {
        decode_png(&self.png)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn solid_for_test(color: [u8; 4]) -> Self {
        let pixels = RgbaImage::from_pixel(SIDE, SIDE, image::Rgba(color));
        let mut png = Vec::new();
        PngEncoder::new(&mut png)
            .write_image(pixels.as_raw(), SIDE, SIDE, ExtendedColorType::Rgba8)
            .unwrap();
        Self::from_png(png).unwrap()
    }
}

fn decode_png(bytes: &[u8]) -> Option<RgbaImage> {
    let mut reader = ImageReader::with_format(Cursor::new(bytes), ImageFormat::Png);
    let mut limits = Limits::default();
    limits.max_image_width = Some(SIDE);
    limits.max_image_height = Some(SIDE);
    limits.max_alloc = Some(256 * 1024);
    reader.limits(limits);
    let image = reader.decode().ok()?;
    (image.width() == SIDE && image.height() == SIDE).then(|| image.into_rgba8())
}

impl std::fmt::Debug for ProfileAvatar {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ProfileAvatar")
            .field("digest", &self.digest)
            .finish_non_exhaustive()
    }
}

impl Serialize for ProfileAvatar {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&STANDARD.encode(&self.png))
    }
}

impl<'de> Deserialize<'de> for ProfileAvatar {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        use serde::de::Error;

        let encoded = String::deserialize(deserializer)?;
        if encoded.len() > MAX_PNG_BYTES.div_ceil(3) * 4 {
            return Err(D::Error::custom("Некорректный размер аватара"));
        }
        let png = STANDARD.decode(encoded).map_err(D::Error::custom)?;
        Self::from_png(png).map_err(D::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    fn png(image: &RgbaImage) -> Vec<u8> {
        let mut bytes = Vec::new();
        PngEncoder::new(&mut bytes)
            .write_image(
                image.as_raw(),
                image.width(),
                image.height(),
                ExtendedColorType::Rgba8,
            )
            .unwrap();
        bytes
    }

    #[test]
    fn avatar_preserves_centered_pixels_transparency_and_portable_identity() {
        let image = RgbaImage::from_fn(240, 120, |x, _| {
            if (40..200).contains(&x) {
                Rgba([255, 85, 10, 96])
            } else {
                Rgba([0, 30, 200, 255])
            }
        });
        let avatar = ProfileAvatar::from_image(png(&image)).unwrap();
        let square = avatar.rgba().unwrap();
        assert_eq!(square.dimensions(), (SIDE, SIDE));
        assert_eq!(square[(0, 0)], Rgba([255, 85, 10, 96]));
        assert_eq!(square[(SIDE - 1, SIDE - 1)], Rgba([255, 85, 10, 96]));

        let restored: ProfileAvatar =
            serde_json::from_str(&serde_json::to_string(&avatar).unwrap()).unwrap();
        assert_eq!(restored.digest(), avatar.digest());
        assert_eq!(restored.rgba().unwrap(), square);
    }

    #[test]
    fn avatar_rejects_oversized_malformed_and_non_square_payloads() {
        assert!(ProfileAvatar::from_png(vec![0; MAX_PNG_BYTES + 1]).is_err());
        assert!(ProfileAvatar::from_png(vec![0; 16]).is_err());
        assert!(ProfileAvatar::from_png(png(&RgbaImage::new(SIDE, SIDE - 1))).is_err());
        assert!(ProfileAvatar::from_png(png(&RgbaImage::new(SIDE + 1, SIDE))).is_err());
        assert!(serde_json::from_str::<ProfileAvatar>(r#""not an avatar""#).is_err());
    }

    #[test]
    fn very_wide_and_tall_images_crop_to_the_center_before_resize() {
        for (width, height) in [(8192, 1), (1, 8192)] {
            let center = Rgba([230, 110, 40, 255]);
            let original = RgbaImage::from_fn(width, height, |x, y| {
                if x + y == 4095 {
                    center
                } else {
                    Rgba([10, 20, 30, 255])
                }
            });
            let avatar = ProfileAvatar::from_image(png(&original))
                .unwrap()
                .rgba()
                .unwrap();
            assert_eq!(avatar.dimensions(), (SIDE, SIDE));
            assert!(avatar.pixels().all(|pixel| *pixel == center));
        }
    }
}
