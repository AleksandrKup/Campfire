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
    pub ring_allowed: bool,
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
    pub fn can_ring(&self) -> bool {
        !self.local && self.ring_allowed && self.voice_channel.is_none()
    }

    pub fn sync_local_voice(&mut self, voice: crate::room::VoiceState) {
        if self.local {
            self.voice_activity.speaking &= self.voice_channel == voice.channel
                && voice.channel.is_some()
                && !voice.muted
                && !voice.deafened;
            self.voice_channel = voice.channel;
            self.voice_activity.muted = voice.muted;
            self.voice_activity.deafened = voice.deafened;
        }
    }

    pub fn apply_activity(
        &mut self,
        activity: ParticipantActivity,
        local_voice: crate::room::VoiceState,
    ) {
        self.voice_channel = activity.channel;
        self.voice_activity.speaking = activity.speaking;
        self.voice_activity.muted = activity.muted;
        self.voice_activity.deafened = activity.deafened;
        self.sharing = activity.sharing;
        self.sync_local_voice(local_voice);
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
    SetVoiceGain(crate::voice::PeerGain),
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
    VoiceGains(std::collections::BTreeMap<String, u16>),
    VoiceGain(Result<crate::voice::PeerGain, crate::voice::PeerGainError>),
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::room::{VoiceChannel, VoiceState};

    fn participant(local: bool) -> RoomParticipant {
        RoomParticipant {
            advertises_avatar: false,
            id: "participant".into(),
            name: "Participant".into(),
            presence: Default::default(),
            avatar: None,
            voice_channel: None,
            voice_activity: crate::voice::PeerActivity {
                speaking: false,
                muted: true,
                deafened: false,
                gain_percent: 100,
            },
            local,
            ring_allowed: true,
            contact: None,
            can_add_friend: false,
            sharing: false,
        }
    }

    fn activity(channel: Option<VoiceChannel>) -> ParticipantActivity {
        ParticipantActivity {
            channel,
            speaking: channel.is_some(),
            muted: false,
            deafened: false,
            sharing: true,
        }
    }

    #[test]
    fn ring_candidates_update_after_join_and_leave_with_no_new_roster() {
        let mut peer = participant(false);
        assert!(peer.can_ring());
        peer.apply_activity(activity(Some(VoiceChannel::General)), VoiceState::default());
        assert!(!peer.can_ring());
        peer.apply_activity(activity(None), VoiceState::default());
        assert!(peer.can_ring());
        peer.ring_allowed = false;
        assert!(!peer.can_ring());
        assert!(!participant(true).can_ring());
    }

    #[test]
    fn delayed_roster_activity_cannot_undo_confirmed_local_voice_state() {
        let mut local = participant(true);
        let joined = VoiceState {
            channel: Some(VoiceChannel::General),
            muted: false,
            deafened: false,
        };

        local.sync_local_voice(joined);
        assert_eq!(local.voice_channel, joined.channel);
        local.apply_activity(activity(None), joined);
        assert_eq!(local.voice_channel, joined.channel);
        assert!(local.sharing);

        local.apply_activity(activity(joined.channel), joined);
        assert!(local.voice_activity.speaking);
        // Confirm a muted local state explicitly; the default microphone
        // preference is enabled and is independent of this stale-roster test.
        let left = VoiceState {
            muted: true,
            ..VoiceState::default()
        };
        local.sync_local_voice(left);
        local.apply_activity(activity(joined.channel), left);
        assert_eq!(local.voice_channel, None);
        assert!(!local.voice_activity.speaking);
        assert!(local.voice_activity.muted);
    }
}
