use crate::{
    media::image_preview,
    networking::files::{self, Attachment},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::Deserialize;
use std::{collections::BTreeMap, path::Path};

const MAX_PREVIEWS: usize = 8;
const MAX_ENCODED_BYTES: usize = image_preview::MAX_THUMBNAIL_BYTES.div_ceil(3) * 4;
pub(crate) type ImagePreviews = BTreeMap<String, String>;

pub(crate) fn prepare(root: &Path, attachments: &[Attachment]) -> ImagePreviews {
    attachments
        .iter()
        .filter(|attachment| image_preview::is_supported_name(&attachment.name))
        .take(MAX_PREVIEWS)
        .filter_map(|attachment| {
            let path = files::existing_outgoing(root, attachment)?;
            let image = image_preview::load(&path, attachment.size, &attachment.sha256)?;
            let thumbnail = image_preview::encode_thumbnail(image)?;
            Some((attachment.id.clone(), STANDARD.encode(thumbnail)))
        })
        .collect()
}

pub(crate) fn read<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<ImagePreviews, D::Error> {
    Ok(ImagePreviews::deserialize(deserializer)?
        .into_iter()
        .filter(|(id, thumbnail)| {
            files::valid_id(id)
                && !thumbnail.is_empty()
                && thumbnail.len() <= MAX_ENCODED_BYTES
                && thumbnail.bytes().all(|character| {
                    character.is_ascii_alphanumeric() || matches!(character, b'+' | b'/' | b'=')
                })
        })
        .take(MAX_PREVIEWS)
        .collect())
}

pub(crate) fn decode(encoded: &str) -> Option<image::RgbaImage> {
    if encoded.len() > MAX_ENCODED_BYTES {
        return None;
    }
    let bytes = STANDARD.decode(encoded).ok()?;
    image_preview::decode(&bytes, 192, 1024 * 1024)
}
