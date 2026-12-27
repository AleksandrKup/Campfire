//! Filesystem ports for room attachments. The transport owns the wire protocol.

use campfire_domain::chat::attachments::Attachment;
use std::{error::Error, fmt, future::Future, path::PathBuf, sync::Arc};

pub type AttachmentIoError = Box<dyn Error + Send + Sync>;

#[derive(Debug)]
pub struct DownloadCancelled;

impl fmt::Display for DownloadCancelled {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("attachment download cancelled")
    }
}
impl Error for DownloadCancelled {}

pub struct PreparedAttachment {
    pub attachment: Attachment,
    pub path: PathBuf,
}

pub struct PreparedBatch {
    pub snapshots: Vec<PreparedAttachment>,
}

/// Stage a complete offer. A failed source leaves no newly prepared snapshots.
pub trait OutgoingAttachments: Send + Sync {
    fn prepare_batch(
        &self,
        paths: Vec<PathBuf>,
        clipboard_images: Vec<Arc<[u8]>>,
    ) -> impl Future<Output = Result<PreparedBatch, AttachmentIoError>> + Send;
}

/// Locate snapshots and check a completed download without connecting to its sender.
pub trait LocalCopies: Send + Sync {
    fn existing_download(&self, attachment: &Attachment) -> Option<PathBuf>;
    fn existing_outgoing(&self, attachment: &Attachment) -> Option<PathBuf>;

    fn verify_download(
        &self,
        attachment: &Attachment,
    ) -> impl Future<Output = Result<(), AttachmentIoError>> + Send;
}

/// Own a resumable download's file and lock until it is closed or published.
pub trait PendingDownload: Send {
    fn offset(&self) -> u64;
    fn append(
        &mut self,
        bytes: &[u8],
    ) -> impl Future<Output = Result<(), AttachmentIoError>> + Send;
    fn matches_checksum(&self, sha256: &str) -> bool;
    fn close(self, discard: bool) -> impl Future<Output = Result<(), AttachmentIoError>> + Send;
    /// Publish the verified partial as a new completed copy.
    fn publish(self) -> impl Future<Output = Result<PathBuf, AttachmentIoError>> + Send;
}

/// A room shutdown interrupts work but must leave a resumable partial intact.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum DownloadStop {
    Pause,
    Cancel,
}

pub trait DownloadStorage: Send + Sync {
    type Pending: PendingDownload;

    /// Open and hash any existing prefix before requesting the remaining bytes.
    fn begin_download(
        &self,
        expected: &Attachment,
        stop: &(impl Fn() -> Option<DownloadStop> + Sync),
    ) -> impl Future<Output = Result<Self::Pending, AttachmentIoError>> + Send;
}
