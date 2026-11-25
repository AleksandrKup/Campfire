//! Operations for the local profile photo, owned by the profile worker.

use super::Avatar;
use crate::session::QueueUnavailable;
use std::{error, fmt};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Request {
    ChooseImage,
    Remove,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    OpenPicker,
    Interrupted,
    InvalidImage,
    Persist,
    WorkspaceClosed,
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::OpenPicker => "could not start the avatar file picker",
            Self::Interrupted => "the avatar picker stopped before returning",
            Self::InvalidImage => "the selected avatar could not be loaded",
            Self::Persist => "could not persist the avatar",
            Self::WorkspaceClosed => "the profile workspace closed during an avatar edit",
        })
    }
}

impl error::Error for Error {}

/// A durable avatar update, including whether the backup could be refreshed.
#[derive(Debug)]
pub enum Update {
    Unchanged,
    Changed {
        avatar: Option<Avatar>,
        backup_warning: bool,
    },
}

pub trait Workspace {
    /// Queue one edit. The next edit may be requested after polling this result.
    fn request_avatar(&mut self, request: Request) -> Result<(), QueueUnavailable>;

    fn poll_avatar(&mut self) -> Option<Result<Update, Error>>;
}
