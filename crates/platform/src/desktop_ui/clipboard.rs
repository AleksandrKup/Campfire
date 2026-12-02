//! Clipboard image import. The caller runs this adapter outside the UI/session loop.
use campfire_application::desktop::ClipboardImageError;
use image::ImageEncoder;
use std::sync::Arc;

pub(super) fn read_image() -> Result<Option<Arc<[u8]>>, ClipboardImageError> {
    let mut clipboard = arboard::Clipboard::new().map_err(|_| ClipboardImageError::Unavailable)?;
    match clipboard.get_image() {
        Ok(image) => encode_image(image).map(Some),
        Err(arboard::Error::ContentNotAvailable) => Ok(None),
        Err(_) => Err(ClipboardImageError::Unavailable),
    }
}

fn encode_image(image: arboard::ImageData<'_>) -> Result<Arc<[u8]>, ClipboardImageError> {
    // Same import bound as 0.1.30. Keep malformed clipboard metadata away from the encoder.
    const MAX_PIXELS: usize = 4096 * 4096;
    let pixels = image
        .width
        .checked_mul(image.height)
        .filter(|pixels| (1..=MAX_PIXELS).contains(pixels))
        .ok_or(ClipboardImageError::TooLarge)?;
    if image.bytes.len() != pixels * 4 {
        return Err(ClipboardImageError::InvalidImage);
    }
    let mut encoded = Vec::new();
    image::codecs::png::PngEncoder::new(&mut encoded)
        .write_image(
            &image.bytes,
            image.width as u32,
            image.height as u32,
            image::ExtendedColorType::Rgba8,
        )
        .map_err(|_| ClipboardImageError::InvalidImage)?;
    Ok(encoded.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::borrow::Cow;

    #[test]
    fn clipboard_pixels_round_trip_without_a_source_file() {
        let rgba = [1, 2, 3, 255, 8, 5, 3, 150];
        let encoded = encode_image(arboard::ImageData {
            width: 2,
            height: 1,
            bytes: Cow::Borrowed(&rgba),
        })
        .unwrap();
        let decoded = image::load_from_memory_with_format(&encoded, image::ImageFormat::Png)
            .unwrap()
            .into_rgba8();
        assert_eq!(decoded.dimensions(), (2, 1));
        assert_eq!(decoded.as_raw(), &rgba);
    }

    #[test]
    fn clipboard_rejects_oversize_or_inconsistent_metadata() {
        for (width, height) in [(0, 0), (4097, 4096), (usize::MAX, 2)] {
            assert_eq!(
                encode_image(arboard::ImageData {
                    width,
                    height,
                    bytes: Cow::Borrowed(&[]),
                }),
                Err(ClipboardImageError::TooLarge)
            );
        }
        assert_eq!(
            encode_image(arboard::ImageData {
                width: 1,
                height: 1,
                bytes: Cow::Borrowed(&[0; 3]),
            }),
            Err(ClipboardImageError::InvalidImage)
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "Uses an isolated Xvfb desktop clipboard; never run on a user's desktop"]
    fn clipboard_native_image_and_text_on_isolated_desktop() {
        let rgba = [27, 128, 210, 255, 40, 50, 60, 255];
        let mut owner = arboard::Clipboard::new().unwrap();
        owner
            .set_image(arboard::ImageData {
                width: 2,
                height: 1,
                bytes: Cow::Borrowed(&rgba),
            })
            .unwrap();
        let png = read_image().unwrap().expect("native image is available");
        let decoded = image::load_from_memory_with_format(&png, image::ImageFormat::Png)
            .unwrap()
            .into_rgba8();
        assert_eq!(decoded.as_raw(), &rgba);
        owner.set_text("Обычный текст".to_owned()).unwrap();
        assert_eq!(read_image().unwrap(), None);
    }
}
