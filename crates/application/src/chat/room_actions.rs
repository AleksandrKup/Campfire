//! Commands and results for acting on messages in the active room.

use crate::{room::RoomMessage, session::QueueUnavailable};

/// A message is identified by its authenticated author and its message ID.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MessageTarget {
    pub author_id: String,
    pub message_id: String,
}

impl MessageTarget {
    pub fn matches(&self, message: &RoomMessage) -> bool {
        self.author_id == message.author_id && self.message_id == message.id
    }
}

impl From<&RoomMessage> for MessageTarget {
    fn from(message: &RoomMessage) -> Self {
        Self {
            author_id: message.author_id.clone(),
            message_id: message.id.clone(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChatAction {
    Edit { target: MessageTarget, text: String },
    Delete(MessageTarget),
    SetPersonalPin { target: MessageTarget, pinned: bool },
    LoadPersonalPins,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PersonalPin {
    pub target: MessageTarget,
    pub message: Option<RoomMessage>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChatActionResult {
    Changed,
    PinChanged { target: MessageTarget, pinned: bool },
    Pins(Vec<PersonalPin>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChatActionError {
    Queue(QueueUnavailable),
    NotConnected,
    Unavailable,
    InvalidChange,
    Persist,
}
