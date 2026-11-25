//! Attachment selection and transfer commands for an active room session.

use crate::{
    chat::room_actions::MessageTarget,
    session::{QueueUnavailable, SessionId},
};
use campfire_domain::chat::channels::TextChannel;
use std::path::PathBuf;

pub use campfire_domain::chat::attachments::MAX_ATTACHMENTS;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Destination {
    pub room_id: String,
    pub session_id: SessionId,
    pub channel: TextChannel,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileInfo {
    pub id: String,
    pub name: String,
    pub size: u64,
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
    Send {
        paths: Vec<PathBuf>,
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
    Picked(Result<Vec<PathBuf>, FileError>),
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
