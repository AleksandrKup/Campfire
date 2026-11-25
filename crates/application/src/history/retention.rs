//! Settings and progress for background pruning of local room history.

use crate::session::QueueUnavailable;

pub use campfire_domain::chat::retention::RetentionPeriod;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Status {
    pub period: RetentionPeriod,
    pub available: bool,
    pub cleaning: bool,
    pub retrying: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Request {
    SetPeriod(RetentionPeriod),
    RunNow,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Queue(QueueUnavailable),
    Disabled,
    SavePolicy,
    Busy,
    Cleanup,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Summary {
    pub removed_messages: u64,
    pub updated_files: u64,
    pub preserved_unknown_lines: u64,
    pub failed_files: u64,
    pub cancelled: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    Status(Status),
    Requested(Result<(), Error>),
    Finished(Summary),
    Failed(Error),
    /// Existing search results for this archive may refer to deleted records.
    ArchiveChanged {
        room_id: String,
    },
}

/// Submit an operation to the workspace that owns the history and its indexes.
pub trait Workspace {
    fn submit_retention(&mut self, request: Request) -> Result<(), QueueUnavailable>;
}
