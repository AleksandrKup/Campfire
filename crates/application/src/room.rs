//! Bounded command and event port for the room and chat workspace.

use crate::{
    chat::MediaPreview,
    chat::drafts::RoomDraftSnapshot,
    chat::media::ChatMedia,
    chat::room_actions::{ChatAction, ChatActionError, ChatActionResult, MessageTarget},
    chat::room_files::{FileError, FileEvent, FileInfo, FileRequest},
    chat::room_reactions::{ReactionError, ReactionRequest, ReactionSummary, ReactionUpdate},
    session::{EventSignal, QueueUnavailable, SessionId},
};
pub use campfire_domain::chat::channels::TextChannel;
pub use campfire_domain::voice_channels::VoiceChannel;
use std::{error::Error, fmt, sync::Arc};

pub mod admission;
pub mod layout;
pub mod library;
pub mod management;
pub mod notice;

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
    pub private_call: bool,
    pub call_layout: layout::CallLayout,
    pub selected_voice_channel: VoiceChannel,
    pub title: String,
    pub invitation: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoomMessage {
    pub author_id: String,
    pub id: String,
    pub author: String,
    pub text: String,
    pub media: Option<MediaPreview>,
    /// The original packed PNG for a visible, on-demand inline image.
    pub media_payload: Option<Arc<ChatMedia>>,
    /// The original message timestamp in Unix seconds.
    pub timestamp: u64,
    pub edited: bool,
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
    ToggleMuted,
    ToggleDeafened,
}

/// The state confirmed by the workspace after applying a voice action.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VoiceState {
    pub channel: Option<VoiceChannel>,
    pub muted: bool,
    pub deafened: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RoomError {
    Queue(QueueUnavailable),
    InvalidTitle,
    InvalidInvitation(admission::AdmissionFailure),
    PrivateInvitation,
    MissingSavedRoom,
    NotConnected,
    EmptyMessage,
    MessageTooLong,
    InvalidMedia,
    ReplyUnavailable,
    AccessRevoked,
    ConnectionFailed(notice::ConnectionCause),
    Disconnected,
    Voice(VoiceError),
}

/// Device failures the call UI can explain in the active language.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VoiceError {
    InputDevice,
    OutputDevice,
    OutputDisconnected,
    Stream,
}

impl fmt::Display for RoomError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{self:?}")
    }
}

impl Error for RoomError {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RoomEvent {
    ResumingAdmission,
    Opened {
        room: RoomInfo,
        history: Vec<RoomMessage>,
        drafts: RoomDraftSnapshot,
    },
    OpenFailed(RoomError),
    Library(Result<library::Changed, crate::profile::SaveError>),
    GameActivity {
        title: Option<String>,
        error: Option<String>,
    },
    ProfileFingerprints(crate::profile::fingerprints::Fingerprints),
    Management(management::Snapshot),
    ManagementFailed(management::Error),
    InvitationCopied(String),
    Invitation(String),
    Members(Vec<crate::contacts::RoomParticipant>),
    MemberActivity {
        peer: String,
        activity: crate::contacts::ParticipantActivity,
    },
    /// Insert or replace a message by its authenticated author and message ID.
    Message(RoomMessage),
    /// Change an existing record without adding it back to the recent tail.
    MessageChanged(RoomMessage),
    Unread(crate::chat::unread::Room),
    Timeline {
        request: crate::chat::timeline::Request,
        result: Result<crate::chat::timeline::Window, crate::chat::timeline::Error>,
    },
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
    VoiceQuality {
        session: SessionId,
        snapshot: crate::voice::quality::Snapshot,
    },
    VoiceFailed {
        error: RoomError,
        state: VoiceState,
    },
    PeerVoiceGain {
        session: SessionId,
        result: Result<crate::voice::PeerGain, crate::voice::PeerGainError>,
    },
    Call(crate::calls::Event),
    ScreenShare {
        session: crate::session::SessionId,
        event: crate::screen_share::Event,
    },
    HistoryRetention(crate::history::retention::Event),
    NetworkSettings(crate::network_settings::Event),
    NotificationsChanged(crate::notifications::Event),
    Attention(crate::notifications::Attention),
    Updates(crate::updates::Snapshot),
    Status(notice::Notice),
    Left,
    Closed(RoomError),
}

pub trait RoomWorkspace: crate::diagnostics::Workspace {
    /// Non-blocking, across all rooms, including the ones already left.
    fn history_write_state(&self) -> crate::history::HistoryWriteState;
    fn request_update(&mut self, request: crate::updates::Request) -> Result<(), QueueUnavailable>;
    /// Queue an open request. Completion is reported as a room event.
    fn open(&mut self, request: RoomRequest) -> Result<(), RoomError>;
    fn leave(&mut self) -> Result<(), RoomError>;
    fn profile_fingerprints(&mut self, peer: Option<String>) -> Result<(), QueueUnavailable>;
    fn remember_window_geometry(&self, geometry: crate::desktop::window_geometry::Geometry);
    fn change_library(&mut self, request: library::Request) -> Result<(), QueueUnavailable>;
    fn manage_room(
        &mut self,
        session: SessionId,
        request: management::Request,
    ) -> Result<(), QueueUnavailable>;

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
        media: Option<Arc<ChatMedia>>,
        reply_to: Option<MessageTarget>,
    ) -> Result<(), RoomError>;

    /// A completed action is delivered as `RoomEvent::ChatAction`.
    fn chat_action(&mut self, action: ChatAction) -> Result<(), ChatActionError>;
    fn read_timeline(
        &mut self,
        request: crate::chat::timeline::Request,
    ) -> Result<(), QueueUnavailable>;
    fn mark_read(
        &mut self,
        room: String,
        channel: Option<TextChannel>,
    ) -> Result<(), QueueUnavailable>;

    /// Queue a reaction for the authenticated local actor of the open room.
    fn react(&mut self, request: ReactionRequest) -> Result<(), ReactionError>;

    fn files(&mut self, request: FileRequest) -> Result<(), FileError>;

    /// Queue a voice action. `VoiceChanged` or `VoiceFailed` reports its result.
    /// Joining opens playback with the microphone muted.
    fn voice(&mut self, request: VoiceRequest) -> Result<(), RoomError>;

    fn set_peer_voice_gain(
        &mut self,
        session: SessionId,
        gain: crate::voice::PeerGain,
    ) -> Result<(), QueueUnavailable>;
    fn call(&mut self, request: crate::calls::Request) -> Result<(), QueueUnavailable>;
    fn poll(&mut self) -> Option<RoomEvent>;
    /// Latest focused-window talk key. A release bypasses the bounded command queue.
    fn focused_talk(&self, held: Option<crate::profile::preferences::TalkShortcut>);

    /// Signal that room or contact events can be polled by the window.
    fn event_signal(&self) -> Arc<dyn EventSignal>;
}
