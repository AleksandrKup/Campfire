//! Rules and data shared by chat use cases.

pub mod attachments;
pub mod channels;
pub mod direct_messages;
pub mod reactions;
pub mod retention;

pub fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
}
