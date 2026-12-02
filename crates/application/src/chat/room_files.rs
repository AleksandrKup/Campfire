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
    Locate,
    Download,
    Cancel,
    Verify,
    Reveal,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FileFilter {
    #[default]
    All,
    Files,
    Images,
    Media,
}

impl FileFilter {
    pub const ALL: [Self; 4] = [Self::All, Self::Files, Self::Images, Self::Media];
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
        filter: FileFilter,
    },
    CancelUpload {
        file_id: String,
        recipient: String,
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
    pub media: Option<super::MediaPreview>,
    pub media_payload: Option<Arc<super::media::ChatMedia>>,
    pub channel: TextChannel,
    pub timestamp: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FilePage {
    pub entries: Vec<ArchivedFiles>,
    pub number: usize,
    pub pages: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileStatus {
    Missing,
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

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TransferDetails {
    pub bytes_per_second: u64,
    pub resumed_bytes: u64,
    pub error: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutgoingFile {
    pub file_id: String,
    pub name: String,
    pub recipient: String,
    pub recipient_name: String,
    pub status: FileStatus,
    pub details: TransferDetails,
    pub cancellable: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FileUpdate {
    Uploads(Vec<OutgoingFile>),
    Transfer {
        target: FileTarget,
        details: TransferDetails,
    },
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
