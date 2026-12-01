//! Commands and events for the desktop contact list and private conversations.

pub use crate::chat::direct_messages::ContactId;
use crate::{profile::Avatar, session::QueueUnavailable};
pub use campfire_domain::chat::direct_messages::{Delivery, Entry, MAX_TEXT_BYTES, Message};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Friend {
    pub room_peer: String,
    pub avatar: Option<Avatar>,
    pub id: ContactId,
    pub name: String,
}

/// Participants advertised by the authenticated room connection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoomParticipant {
    pub advertises_avatar: bool,
    pub id: String,
    pub name: String,
    pub presence: crate::profile::status::ProfilePresence,
    pub avatar: Option<Avatar>,
    pub voice_channel: Option<crate::room::VoiceChannel>,
    pub voice_activity: crate::voice::PeerActivity,
    pub local: bool,
    pub can_ring: bool,
    pub contact: Option<ContactId>,
    pub can_add_friend: bool,
    pub sharing: bool,
}

/// Live presence that can change without rebuilding the participant roster.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ParticipantActivity {
    pub channel: Option<crate::room::VoiceChannel>,
    pub speaking: bool,
    pub muted: bool,
    pub deafened: bool,
    pub sharing: bool,
}

impl RoomParticipant {
    pub fn apply_activity(&mut self, activity: ParticipantActivity) {
        self.voice_channel = activity.channel;
        self.voice_activity.speaking = activity.speaking;
        self.voice_activity.muted = activity.muted;
        self.voice_activity.deafened = activity.deafened;
        self.sharing = activity.sharing;
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Incoming,
    Outgoing,
}

pub struct FriendRequest {
    pub id: String,
    pub name: String,
    pub room_id: String,
    pub room_name: Option<String>,
    pub room_member_key: String,
    pub contact_key: String,
    pub direction: Direction,
    pub in_original_room: bool,
    pub peer_available: bool,
}

#[derive(Clone, Debug)]
pub enum ManagementRequest {
    Add { room_id: String, peer: String },
    Accept(String),
    Decline(String),
    Cancel(String),
    Remove(ContactId),
    Block(ContactId),
    Unblock(ContactId),
}

pub enum Request {
    Manage(ManagementRequest),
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
    NotInOriginalRoom,
    Blocked,
    AlreadyFriend,
    RequestUnavailable,
    ContactConnecting,
    Save,
}

pub enum Event {
    Friends(Vec<Friend>),
    Management {
        requests: Vec<FriendRequest>,
        blocked: Vec<Friend>,
    },
    Managed(Result<(), Error>),
    Online {
        contact: ContactId,
        online: bool,
        presence: crate::profile::status::ProfilePresence,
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
