pub mod progress;
pub(crate) const DOWNLOAD_LOCK_FILE: &str = ".download.lock";
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, path::PathBuf, sync::Arc};
use tokio::sync::RwLock;

mod batch;
mod local;
pub(crate) use batch::prepare_batch;
mod partial;
#[cfg(test)]
mod resume_tests;
#[cfg(test)]
mod tests;
mod transfer;
pub(crate) mod uploads;
pub(crate) use local::published_snapshots;
#[cfg(test)]
use local::restore;
pub use local::{existing_download, existing_outgoing, prepare, verify_download};
pub use transfer::download;
pub(crate) use transfer::serve;
#[cfg(test)]
use transfer::{receive_download, receive_download_with_open};
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Attachment {
    pub id: String,
    pub name: String,
    pub size: u64,
    pub sha256: String,
}

pub type Registry = Arc<RwLock<HashMap<String, (Attachment, PathBuf)>>>;
#[cfg(test)]
pub(crate) static FIXTURE_SEND_DELAY_MILLISECONDS: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);

pub fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
}

const SOURCE_NAME_CHARS: usize = 150;
const CLIPBOARD_IMAGE_NAME: &str = "Изображение.png";

fn safe_name(name: &str) -> String {
    sanitize_name(name, SOURCE_NAME_CHARS)
}

// prepare() stores the wire name verbatim after adding the protective prefix
// to up to 150 source characters. Preserve that prefix on outgoing lookups.
fn outgoing_snapshot_name(name: &str) -> String {
    if name == CLIPBOARD_IMAGE_NAME {
        // Clipboard images already use a fixed safe name on disk.
        return name.to_owned();
    }
    let prefix_chars = if name.starts_with("file_") {
        "file_".len()
    } else {
        0
    };
    sanitize_name(name, SOURCE_NAME_CHARS + prefix_chars)
}

fn native_filename(filename: String) -> String {
    #[cfg(target_os = "linux")]
    if filename.len() > 255 {
        let extension = filename
            .rfind('.')
            .filter(|index| filename.len() - index <= 24);
        let suffix = extension.map_or("", |index| &filename[index..]);
        let boundary = filename.floor_char_boundary(255 - suffix.len());
        return format!(
            "{}{suffix}",
            filename[..boundary].trim_end_matches([' ', '.'])
        );
    }
    filename
}

fn sanitize_name(name: &str, max_chars: usize) -> String {
    let cleaned: String = name
        .chars()
        .take(max_chars)
        .map(|character| {
            if character.is_control() || "<>:\"/\\|?*".contains(character) {
                '_'
            } else {
                character
            }
        })
        .collect();
    let cleaned = cleaned.trim_matches([' ', '.']);
    // A prefix also avoids Windows device names such as CON, NUL and COM1.
    let prefixed = if cleaned.starts_with("file_") {
        cleaned.to_owned()
    } else {
        format!(
            "file_{}",
            if cleaned.is_empty() {
                "attachment"
            } else {
                cleaned
            }
        )
    };
    // Keep every previously valid Windows name unchanged. The character cap
    // above alone cannot bound UTF-16 when the source contains emoji.
    let mut units = 0;
    let bounded: String = prefixed
        .chars()
        .take_while(|character| {
            units += character.len_utf16();
            units <= 255
        })
        .collect();
    bounded.trim_end_matches([' ', '.']).to_owned()
}
