//! Commands and events for the desktop contact list and private conversations.

pub use crate::chat::direct_messages::ContactId;
use crate::session::QueueUnavailable;
pub use campfire_domain::chat::direct_messages::{Delivery, Entry, MAX_TEXT_BYTES, Message};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Friend {
    pub id: ContactId,
    pub name: String,
}

pub enum Request {
    ReadHistory(ContactId),
    Send {
        contact: ContactId,
        text: String,
    },
    Retry {
        contact: ContactId,
        message: Message,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    Queue(QueueUnavailable),
    ContactUnavailable,
    InvalidMessage,
    ReadHistory,
    Send,
}

pub enum Event {
    Friends(Vec<Friend>),
    Online {
        contact: ContactId,
        online: bool,
    },
    History {
        contact: ContactId,
        entries: Result<Vec<Entry>, Error>,
    },
    Received {
        contact: ContactId,
        entry: Entry,
    },
    Sent {
        contact: ContactId,
        entry: Result<Entry, Error>,
    },
}

/// Uses the same contact session as the room workspace.
pub trait Workspace {
    fn try_contact_request(&mut self, request: Request) -> Result<(), QueueUnavailable>;
    fn poll_contact_event(&mut self) -> Option<Event>;
}
