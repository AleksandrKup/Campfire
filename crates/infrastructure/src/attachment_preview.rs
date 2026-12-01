//! Verify a bounded local image before producing display pixels.
use campfire_application::chat::{
    ImagePixels,
    attachment_storage::LocalCopies,
    room_files::{AttachmentImages, FileInfo, ImageLoad, ImageSize, supports_image},
};
use image::{ImageFormat, ImageReader, Limits, RgbaImage};
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{Cursor, Read},
    path::Path,
};

pub const MAX_SOURCE_BYTES: u64 = 64 * 1024 * 1024;

/// Read the verified local file on a worker and bound the size of its display texture.
pub fn load_for_viewer(
    path: &Path,
    expected_size: u64,
    expected_sha256: &str,
) -> Option<RgbaImage> {
    load_attachment_image(path, expected_size, expected_sha256, 2048)
}

pub fn load_for_chat(path: &Path, expected_size: u64, expected_sha256: &str) -> Option<RgbaImage> {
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

impl AttachmentImages for crate::attachments::LocalAttachments {
    fn load(&self, file: FileInfo, own: bool, size: ImageSize) -> ImageLoad {
        let files = self.clone();
        Box::pin(async move {
            tokio::task::spawn_blocking(move || {
                if !supports_image(&file.name) {
                    return None;
                }
                let path = if own {
                    files.existing_outgoing(&file)
                } else {
                    files.existing_download(&file)
                }?;
                let image = match size {
                    ImageSize::Inline => load_for_chat(&path, file.size, &file.sha256),
                    ImageSize::Viewer => load_for_viewer(&path, file.size, &file.sha256),
                }?;
                Some(ImagePixels {
                    width: image.width(),
                    height: image.height(),
                    rgba: image.into_raw().into(),
                })
            })
            .await
            .ok()
            .flatten()
        })
    }
}
