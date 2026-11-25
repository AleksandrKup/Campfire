use crate::identifiers::valid_id;
use serde::Deserialize;
use std::collections::BTreeMap;

pub(crate) const MAX_PREVIEWS: usize = 8;
pub(crate) const MAX_THUMBNAIL_BYTES: usize = 6 * 1024;
pub(crate) const MAX_ENCODED_BYTES: usize = MAX_THUMBNAIL_BYTES.div_ceil(3) * 4;
pub(crate) type ImagePreviews = BTreeMap<String, String>;

pub(crate) fn read<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<ImagePreviews, D::Error> {
    Ok(ImagePreviews::deserialize(deserializer)?
        .into_iter()
        .filter(|(id, thumbnail)| {
            valid_id(id)
                && !thumbnail.is_empty()
                && thumbnail.len() <= MAX_ENCODED_BYTES
                && thumbnail.bytes().all(|character| {
                    character.is_ascii_alphanumeric() || matches!(character, b'+' | b'/' | b'=')
                })
        })
        .take(MAX_PREVIEWS)
        .collect())
}
