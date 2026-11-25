//! Portable data usage and management of a downloaded attachment's local copy.

use crate::session::{QueueUnavailable, SessionId};

/// A copy selected from one completed scan. The adapter also revalidates its
/// filesystem identity before deletion.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CopyId {
    pub scan: SessionId,
    pub position: usize,
}

#[derive(Clone, Copy, Default)]
pub struct Totals {
    pub bytes: u64,
    pub files: u64,
}

pub struct Copy {
    pub id: CopyId,
    pub attachment_id: String,
    pub file_name: String,
    pub bytes: u64,
    pub partial: bool,
}

pub struct Inventory {
    /// Order: chats, files, settings, other.
    pub categories: [Totals; 4],
    pub copies: Vec<Copy>,
    pub skipped: u64,
    pub incomplete: bool,
}

#[derive(Clone, Copy)]
pub enum Request {
    Scan,
    Remove(CopyId),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Queue(QueueUnavailable),
    Scan,
    Remove,
    StaleCopy,
    WorkerStopped,
}

pub enum Event {
    Scanned(Inventory),
    Removed {
        attachment_id: String,
        bytes: u64,
        partial: bool,
    },
    Failed(Error),
}

/// A nonblocking port for a single filesystem operation at a time.
pub trait Workspace {
    fn submit(&mut self, request: Request) -> Result<(), QueueUnavailable>;
    fn poll(&mut self) -> Option<Event>;
}
