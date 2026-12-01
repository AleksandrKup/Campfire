use crate::{
    contacts::ContactId,
    profile::preferences::{FriendFilter, RoomFilter},
};
use std::collections::HashSet;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Preferences {
    pub room_filter: RoomFilter,
    pub friend_filter: FriendFilter,
    pub favorite_rooms: HashSet<String>,
    pub favorite_friends: HashSet<ContactId>,
    pub layout: Layout,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
    pub channels: u16,
    pub members: u16,
    pub show_members: bool,
}

impl Default for Layout {
    fn default() -> Self {
        Self {
            channels: 250,
            members: 205,
            show_members: true,
        }
    }
}

#[derive(Clone, Debug)]
pub enum Request {
    RoomFilter(RoomFilter),
    FriendFilter(FriendFilter),
    ToggleRoomFavorite(String),
    ToggleFriendFavorite(ContactId),
    RemoveRoom(String),
    SetLayout(Layout),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Changed {
    pub preferences: Preferences,
    pub removed_room: Option<String>,
}
