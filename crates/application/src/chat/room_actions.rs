//! Commands and results for acting on messages in the active room.

use crate::{room::RoomMessage, session::QueueUnavailable};

/// A message is identified by its authenticated author and its message ID.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PinScope {
    Personal,
    Shared,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChatAction {
    Edit {
        target: MessageTarget,
        text: String,
    },
    Delete(MessageTarget),
    SetPin {
        scope: PinScope,
        target: MessageTarget,
        pinned: bool,
    },
    LoadPins(PinScope),
    /// Read only originals referenced by the visible window and the personal pin keys.
    LoadContext {
        ticket: u64,
        targets: Vec<MessageTarget>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PinPreview {
    pub target: MessageTarget,
    pub message: Option<RoomMessage>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChatContext {
    pub personal_pins: Vec<MessageTarget>,
    pub references: Vec<PinPreview>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChatActionResult {
    Context {
        ticket: u64,
        result: Result<ChatContext, ChatActionError>,
    },
    Changed,
    PinChanged {
        scope: PinScope,
        target: MessageTarget,
        pinned: bool,
    },
    Pins {
        scope: PinScope,
        pins: Vec<PinPreview>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChatActionError {
    Queue(QueueUnavailable),
    NotConnected,
    Unavailable,
    InvalidChange,
    PinPermission,
    Persist,
}
