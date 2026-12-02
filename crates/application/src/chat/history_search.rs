//! Search and page the saved message archive from a desktop presentation.

use super::MediaPreview;
use crate::history::archive::ArchiveReadError;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FileFilter {
    #[default]
    All,
    WithFiles,
    WithoutFiles,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Filters {
    pub text: String,
    pub author: String,
    pub after: String,
    pub before: String,
    pub files: FileFilter,
}

impl Filters {
    pub fn active_filters(&self) -> usize {
        usize::from(!self.author.trim().is_empty())
            + usize::from(!self.after.trim().is_empty() || !self.before.trim().is_empty())
            + usize::from(self.files != FileFilter::All)
    }

    pub fn is_active(&self) -> bool {
        !self.text.trim().is_empty() || self.active_filters() != 0
    }
}

#[derive(Clone, Debug)]
pub struct SearchRoom {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Debug)]
pub enum Scope {
    Room(SearchRoom),
    /// Search every local room archive. The list supplies known room names.
    All(Vec<SearchRoom>),
}

pub struct Request {
    pub scope: Scope,
    pub filters: Filters,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SearchError {
    InvalidDate,
    InvalidRange,
    CouldNotStart,
    Interrupted,
    Archive(ArchiveReadError),
}

impl From<ArchiveReadError> for SearchError {
    fn from(error: ArchiveReadError) -> Self {
        Self::Archive(error)
    }
}

pub struct Match {
    pub room_id: String,
    pub channel: crate::room::TextChannel,
    pub target: crate::chat::room_actions::MessageTarget,
    pub room_name: String,
    pub snippet: String,
    pub message: ArchivedMessage,
}

pub struct ArchivedMessage {
    pub timestamp: u64,
    pub author: String,
    pub text: String,
    pub attachments: String,
    pub media: Option<MediaPreview>,
}

pub struct Page {
    pub matches: Vec<Match>,
    pub number: usize,
    pub total: u64,
    pub has_older: bool,
    pub skipped_lines: u64,
    pub unavailable_files: u64,
}

#[derive(Clone, Copy)]
pub enum Direction {
    Newer,
    Older,
}

pub enum Found {
    Page(Page),
    Context(Vec<ArchivedMessage>),
}

/// A window owns one search and polls bounded background results. Cancelling
/// clears its current archive snapshot and prevents older results from applying.
pub trait HistorySearch {
    fn start(&mut self, request: Request) -> Result<(), SearchError>;
    fn page(&mut self, direction: Direction) -> Result<(), SearchError>;
    fn context(&mut self, match_index: usize) -> Result<(), SearchError>;
    fn poll(&mut self) -> Option<Result<Found, SearchError>>;
    fn cancel(&mut self);
}
