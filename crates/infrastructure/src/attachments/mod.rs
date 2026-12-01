//! Local snapshots, verified downloads and attachment lookup.

mod incoming;
mod local_copies;
mod outgoing;

use std::path::PathBuf;

#[cfg(feature = "test-support")]
#[doc(hidden)]
pub mod test_support {
    pub use super::incoming::{begin_download_with_open, partial_path};
    pub use super::outgoing::test_support::{prepare, restore};

    pub fn safe_name(name: &str) -> String {
        super::safe_name(name)
    }

    pub fn native_filename(filename: String) -> String {
        super::native_filename(filename)
    }
}

#[derive(Clone)]
pub struct LocalAttachments {
    root: PathBuf,
}

impl LocalAttachments {
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }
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
