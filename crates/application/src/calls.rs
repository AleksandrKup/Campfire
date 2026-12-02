//! Commands and read model for authenticated room and contact calls.

use crate::{
    contacts::ContactId,
    room::VoiceChannel,
    session::{QueueUnavailable, SessionId},
};
pub use campfire_domain::calls::{CallPhase, CallTarget, EndReason, missed::MissedReason};
use std::collections::BTreeSet;

#[derive(Clone, Debug)]
pub enum Request {
    RingRoom {
        session: SessionId,
        channel: VoiceChannel,
        recipients: Option<BTreeSet<String>>,
        contacts: BTreeSet<ContactId>,
    },
    CallContacts(BTreeSet<ContactId>),
    /// Join the friend's current channel, or invite them into this room.
    /// A separate private room is used only when there is no current room.
    CallFriend(ContactId),
    Answer {
        invitation: u64,
        accept: bool,
    },
    Cancel {
        target: CallTarget,
        call_id: String,
    },
    Dismiss {
        target: CallTarget,
        call_id: String,
    },
    End,
    ReadMissed,
    Layout(crate::room::layout::Request),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Incoming {
    pub invitation: u64,
    pub name: String,
    pub channel: VoiceChannel,
    pub room_name: Option<String>,
    pub private_call: bool,
    pub replaces_voice: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outgoing {
    pub target: CallTarget,
    pub call_id: String,
    pub name: String,
    pub phase: CallPhase,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Snapshot {
    pub incoming: Option<Incoming>,
    pub outgoing: Vec<Outgoing>,
    pub preparing: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Queue(QueueUnavailable),
    Busy,
    RoomUnavailable,
    ContactUnavailable,
    NoRecipients,
    Connection,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    Changed(Snapshot),
    Failed(Error),
    Ended(EndReason),
    Missed(Vec<MissedCall>),
    Layout(crate::room::layout::Event),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MissedCall {
    pub name: String,
    pub timestamp: u64,
    pub source: Source,
    pub reason: MissedReason,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Contact,
    Room,
}
