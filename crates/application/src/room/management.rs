use crate::session::SessionId;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Lifetime {
    OneHour,
    OneDay,
    #[default]
    SevenDays,
}

impl Lifetime {
    pub const ALL: [Self; 3] = [Self::OneHour, Self::OneDay, Self::SevenDays];
}

#[derive(Clone, Debug)]
pub enum Request {
    CopyInvitation,
    CreateInvitation(Lifetime),
    PrepareInvitationHere,
    SetNickname(String),
    SetAccess { member: String, revoked: bool },
    SetOrganizer { member: String, may_admit: bool },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MemberAccess {
    pub member: String,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Organizer {
    pub member: String,
    pub name: String,
    pub may_admit: bool,
    pub expires_at: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Snapshot {
    pub session: SessionId,
    pub owner: bool,
    pub private_call: bool,
    pub may_prepare_invitation: bool,
    pub mapping_pending: bool,
    pub invitation_expires_at: u64,
    pub nickname: String,
    pub revoked: Vec<MemberAccess>,
    pub organizers: Vec<Organizer>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    RoomChanged,
    Permission,
    InvalidMember,
    InvitationUnavailable,
    InvalidNickname,
    SaveNickname,
    Queue,
}
