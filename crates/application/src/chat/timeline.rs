use crate::{
    chat::room_actions::MessageTarget,
    room::{RoomMessage, TextChannel},
    session::SessionId,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Anchor {
    Before(MessageTarget),
    After(MessageTarget),
    At(MessageTarget),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    pub session: SessionId,
    pub ticket: u64,
    pub channel: TextChannel,
    pub anchor: Anchor,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Window {
    pub channel: TextChannel,
    pub messages: Vec<RoomMessage>,
    pub has_older: bool,
    pub has_newer: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Unavailable,
    Read,
}
