//! Bounded command and event port for the room and chat workspace.

use crate::{
    chat::drafts::RoomDraftSnapshot,
    chat::room_actions::{ChatAction, ChatActionError, ChatActionResult, MessageTarget},
    chat::room_files::{FileError, FileEvent, FileInfo, FileRequest},
    chat::room_reactions::{ReactionError, ReactionRequest, ReactionSummary, ReactionUpdate},
    session::{QueueUnavailable, SessionId},
};
pub use campfire_domain::chat::channels::TextChannel;
pub use campfire_domain::voice_channels::VoiceChannel;
use std::{error::Error, fmt};

pub mod layout;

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
    pub session_id: SessionId,
    pub can_manage_shared_pins: bool,
    pub title: String,
    pub invitation: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoomMessage {
    pub author_id: String,
    pub id: String,
    pub author: String,
    pub text: String,
    /// The original message timestamp in Unix seconds.
    pub timestamp: u64,
    pub channel: TextChannel,
    pub own: bool,
    pub deleted: bool,
    pub editable: bool,
    pub reply_to: Option<MessageTarget>,
    pub reactions: ReactionSummary,
    pub attachments: Vec<FileInfo>,
}

/// An action on the local voice session of the open room.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VoiceRequest {
    Join(VoiceChannel),
    Leave,
    SetMuted(bool),
    SetDeafened(bool),
}

/// The state confirmed by the workspace after applying a voice action.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VoiceState {
    pub channel: Option<VoiceChannel>,
    pub muted: bool,
    pub deafened: bool,
}

impl Default for VoiceState {
    fn default() -> Self {
        Self {
            channel: None,
            muted: true,
            deafened: false,
        }
    }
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
    ReplyUnavailable,
    AccessRevoked,
    Disconnected,
    PushToTalkUnavailable,
    Voice(String),
}

impl fmt::Display for RoomError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidInvitation(error) | Self::Voice(error) => formatter.write_str(error),
            Self::Queue(_) => formatter.write_str("Команда не отправлена. Повторите попытку."),
            Self::InvalidTitle => formatter.write_str("Введите название комнаты"),
            Self::PrivateInvitation => {
                formatter.write_str("Приватные звонки недоступны в этой сборке")
            }
            Self::MissingSavedRoom => formatter.write_str("Сохранённая комната не найдена"),
            Self::NotConnected => formatter.write_str("Сначала войдите в комнату"),
            Self::EmptyMessage => formatter.write_str("Введите сообщение"),
            Self::MessageTooLong => formatter.write_str("Сообщение слишком длинное"),
            Self::ReplyUnavailable => formatter.write_str("Исходное сообщение недоступно"),
            Self::AccessRevoked => {
                formatter.write_str("Владелец комнаты отозвал доступ для этого ключа")
            }
            Self::Disconnected => formatter.write_str("Соединение с комнатой закрыто"),
            Self::PushToTalkUnavailable => {
                formatter.write_str("Push-to-Talk недоступен в этом окне. Микрофон выключен.")
            }
        }
    }
}

impl Error for RoomError {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RoomEvent {
    Opened {
        room: RoomInfo,
        history: Vec<RoomMessage>,
        drafts: RoomDraftSnapshot,
    },
    OpenFailed(RoomError),
    Invitation(String),
    Members(Vec<crate::contacts::RoomParticipant>),
    /// Insert or replace a message by its authenticated author and message ID.
    Message(RoomMessage),
    SendAccepted,
    SendFailed(RoomError),
    ChatAction(Result<ChatActionResult, ChatActionError>),
    Reactions(ReactionUpdate),
    ReactionFailed {
        error: ReactionError,
        local: bool,
    },
    Files(FileEvent),
    SharedPins(Vec<MessageTarget>),
    VoiceChanged(VoiceState),
    VoiceFailed {
        error: RoomError,
        state: VoiceState,
    },
    HistoryRetention(crate::history::retention::Event),
    NetworkSettings(crate::network_settings::Event),
    NotificationsChanged(crate::notifications::Event),
    Attention(crate::notifications::Attention),
    Status(String),
    Left,
    Closed(RoomError),
}

pub trait RoomWorkspace {
    /// Queue an open request. Completion is reported as a room event.
    fn open(&mut self, request: RoomRequest) -> Result<(), RoomError>;
    fn leave(&mut self) -> Result<(), RoomError>;

    /// Queue a snapshot for the profile owner, including when replacing a room.
    fn save_drafts(
        &mut self,
        room_id: String,
        drafts: RoomDraftSnapshot,
    ) -> Result<(), QueueUnavailable>;

    /// Queue a send request. Clear the draft only after SendAccepted.
    fn send(
        &mut self,
        channel: TextChannel,
        text: String,
        reply_to: Option<MessageTarget>,
    ) -> Result<(), RoomError>;

    /// A completed action is delivered as `RoomEvent::ChatAction`.
    fn chat_action(&mut self, action: ChatAction) -> Result<(), ChatActionError>;

    /// Queue a reaction for the authenticated local actor of the open room.
    fn react(&mut self, request: ReactionRequest) -> Result<(), ReactionError>;

    fn files(&mut self, request: FileRequest) -> Result<(), FileError>;

    /// Queue a voice action. `VoiceChanged` or `VoiceFailed` reports its result.
    /// Joining opens playback with the microphone muted.
    fn voice(&mut self, request: VoiceRequest) -> Result<(), RoomError>;
    fn poll(&mut self) -> Option<RoomEvent>;
}
