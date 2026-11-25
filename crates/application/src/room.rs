//! Bounded command and event port for the room and chat workspace.

use crate::session::QueueUnavailable;
pub use campfire_domain::chat::channels::TextChannel;
use std::{error::Error, fmt};

/// The portable profile's room entry, shared by the desktop shells.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct SavedRoom {
    pub name: String,
    pub invite: String,
    pub id: String,
}

impl SavedRoom {
    pub fn remember(self, rooms: &mut Vec<Self>, last_invite: &mut String) {
        last_invite.clone_from(&self.invite);
        if let Some(saved) = rooms.iter_mut().find(|saved| saved.id == self.id) {
            *saved = self;
        } else {
            rooms.push(self);
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RoomRequest {
    Create(String),
    Join(String),
    Saved(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoomInfo {
    pub id: String,
    pub title: String,
    pub invitation: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoomMessage {
    pub author_id: String,
    pub id: String,
    pub author: String,
    pub text: String,
    pub channel: TextChannel,
    pub own: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RoomError {
    Queue(QueueUnavailable),
    InvalidTitle,
    InvalidInvitation(String),
    PrivateInvitation,
    MissingSavedRoom,
    NotConnected,
    EmptyMessage,
    MessageTooLong,
    AccessRevoked,
    Disconnected,
}

impl fmt::Display for RoomError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidInvitation(error) => formatter.write_str(error),
            Self::Queue(_) => formatter.write_str("Команда не отправлена. Повторите попытку."),
            Self::InvalidTitle => formatter.write_str("Введите название комнаты"),
            Self::PrivateInvitation => {
                formatter.write_str("Приватные звонки открываются в основном окне")
            }
            Self::MissingSavedRoom => formatter.write_str("Сохранённая комната не найдена"),
            Self::NotConnected => formatter.write_str("Сначала войдите в комнату"),
            Self::EmptyMessage => formatter.write_str("Введите сообщение"),
            Self::MessageTooLong => formatter.write_str("Сообщение слишком длинное"),
            Self::AccessRevoked => {
                formatter.write_str("Владелец комнаты отозвал доступ для этого ключа")
            }
            Self::Disconnected => formatter.write_str("Соединение с комнатой закрыто"),
        }
    }
}

impl Error for RoomError {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RoomEvent {
    Opened {
        room: RoomInfo,
        history: Vec<RoomMessage>,
    },
    OpenFailed(RoomError),
    Invitation(String),
    Members(Vec<String>),
    /// Insert or replace a message by its authenticated author and message ID.
    Message(RoomMessage),
    SendAccepted,
    SendFailed(RoomError),
    Status(String),
    Left,
    Closed(RoomError),
}

pub trait RoomWorkspace {
    /// Queue an open request. Completion is reported as a room event.
    fn open(&mut self, request: RoomRequest) -> Result<(), RoomError>;
    fn leave(&mut self) -> Result<(), RoomError>;

    /// Queue a send request. Clear the draft only after SendAccepted.
    fn send(&mut self, channel: TextChannel, text: String) -> Result<(), RoomError>;
    fn poll(&mut self) -> Option<RoomEvent>;
}
