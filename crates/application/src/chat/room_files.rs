//! Attachment selection and transfer commands for an active room session.

use super::ImagePixels;
use crate::{
    chat::room_actions::MessageTarget,
    session::{QueueUnavailable, SessionId},
};
use campfire_domain::chat::channels::TextChannel;
use std::path::PathBuf;
use std::sync::Arc;

pub use campfire_domain::chat::attachments::MAX_ATTACHMENTS;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Destination {
    pub room_id: String,
    pub session_id: SessionId,
    pub channel: TextChannel,
}

pub use campfire_domain::chat::attachments::Attachment as FileInfo;

/// Decode a verified local copy on a blocking worker. All pixels are tightly packed RGBA.
pub trait AttachmentImages: Send + Sync {
    fn load(&self, file: FileInfo, own: bool, size: ImageSize) -> ImageLoad;
}

pub type ImageLoad =
    std::pin::Pin<Box<dyn std::future::Future<Output = Option<ImagePixels>> + Send>>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageSize {
    Inline,
    Viewer,
}

pub fn supports_image(name: &str) -> bool {
    std::path::Path::new(name)
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            ["png", "jpg", "jpeg"]
                .iter()
                .any(|known| known.eq_ignore_ascii_case(ext))
        })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileTarget {
    pub message: MessageTarget,
    pub file_id: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileOperation {
    Download,
    Cancel,
    Verify,
    Reveal,
}

#[derive(Debug)]
pub enum FileAction {
    Pick,
    PasteImage,
    Send {
        paths: Vec<PathBuf>,
        clipboard_images: Vec<Arc<[u8]>>,
        caption: String,
    },
    List {
        query: String,
        page: usize,
    },
    File {
        target: FileTarget,
        operation: FileOperation,
    },
}

#[derive(Debug)]
pub struct FileRequest {
    pub destination: Destination,
    pub ticket: SessionId,
    pub action: FileAction,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileError {
    Queue(QueueUnavailable),
    Busy,
    DestinationChanged,
    NoFiles,
    TooManyFiles,
    CaptionTooLong,
    FileUnavailable,
    ReadHistory,
    OpenPicker,
    Clipboard(crate::desktop::ClipboardImageError),
    Prepare,
    Download,
    Verify,
    Reveal,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArchivedFiles {
    pub message: MessageTarget,
    pub author: String,
    pub own: bool,
    pub files: Vec<FileInfo>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FilePage {
    pub entries: Vec<ArchivedFiles>,
    pub number: usize,
    pub pages: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileStatus {
    Queued,
    Downloading {
        received: u64,
        total: u64,
    },
    Saving,
    Downloaded,
    Cancelled,
    Verified,
    Revealed,
    Failed {
        operation: FileOperation,
        error: FileError,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FileUpdate {
    Automatic {
        target: FileTarget,
    },
    Picked(Result<Vec<PathBuf>, FileError>),
    Pasted(Result<Option<Arc<[u8]>>, FileError>),
    Sent(Result<(), FileError>),
    Listed(Result<FilePage, FileError>),
    File {
        target: FileTarget,
        status: FileStatus,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileEvent {
    pub destination: Destination,
    pub ticket: SessionId,
    pub update: FileUpdate,
}
