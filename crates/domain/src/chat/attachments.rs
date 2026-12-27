use super::valid_id;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Attachment {
    pub id: String,
    pub name: String,
    pub size: u64,
    pub sha256: String,
}

pub const MAX_ATTACHMENTS: usize = 32;

pub fn valid_metadata(attachment: &Attachment) -> bool {
    valid_id(&attachment.id)
        && !attachment.name.is_empty()
        && attachment.name.len() < 1024
        && attachment.sha256.len() == 64
        && attachment
            .sha256
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit())
}

pub fn read_attachments<'de, Deserializer: serde::Deserializer<'de>>(
    deserializer: Deserializer,
) -> Result<Vec<Attachment>, Deserializer::Error> {
    // Apply the protocol limit while reading, before allocating a potentially
    // much larger vector for a record we would only reject afterwards.
    struct Attachments;
    impl<'de> serde::de::Visitor<'de> for Attachments {
        type Value = Vec<Attachment>;

        fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            write!(formatter, "a list of up to {MAX_ATTACHMENTS} attachments")
        }

        fn visit_seq<S: serde::de::SeqAccess<'de>>(
            self,
            mut items: S,
        ) -> Result<Self::Value, S::Error> {
            use serde::de::Error;
            let hint = items.size_hint().unwrap_or_default();
            if hint > MAX_ATTACHMENTS {
                return Err(S::Error::invalid_length(hint, &self));
            }
            let mut files: Vec<Attachment> = Vec::with_capacity(hint);
            while let Some(file) = items.next_element::<Attachment>()? {
                if files.len() == MAX_ATTACHMENTS {
                    return Err(S::Error::invalid_length(files.len() + 1, &self));
                }
                if !valid_metadata(&file) || files.iter().any(|previous| previous.id == file.id) {
                    return Err(S::Error::custom("invalid message attachment list"));
                }
                files.push(file);
            }
            Ok(files)
        }
    }

    deserializer.deserialize_seq(Attachments)
}
