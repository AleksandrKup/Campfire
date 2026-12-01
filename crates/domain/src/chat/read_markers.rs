//! Arrival-order read cursors and unread counts for room histories.

use super::{ChatMessage, identity::MessageKey};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct RoomMarker {
    last_read: Option<MessageKey>,
    first_unread: Option<MessageKey>,
    unread: u64,
    read_saved_history_on_open: bool,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ReadMarkers {
    rooms: HashMap<String, RoomMarker>,
}

impl ReadMarkers {
    pub fn contains_room(&self, room: &str) -> bool {
        self.rooms.contains_key(room)
    }

    pub fn count(&self, room: &str) -> u64 {
        self.rooms.get(room).map_or(0, |marker| marker.unread)
    }
    pub fn first(&self, room: &str) -> Option<&MessageKey> {
        self.rooms.get(room)?.first_unread.as_ref()
    }

    /// Record an authenticated, deduplicated delivery in arrival order.
    pub fn receive<Reply>(
        &mut self,
        room: &str,
        message: &ChatMessage<Reply>,
        own_id: &str,
    ) -> bool {
        if message.author == own_id || message.is_deleted() {
            return false;
        }
        let marker = self.rooms.entry(room.into()).or_default();
        if marker.unread == 0 {
            marker.first_unread = Some(MessageKey::from(message));
        }
        marker.unread = marker.unread.saturating_add(1);
        true
    }

    pub fn read_all<Reply>(
        &mut self,
        room: &str,
        last_message: Option<&ChatMessage<Reply>>,
    ) -> bool {
        self.read_through(room, last_message.map(MessageKey::from))
    }

    pub fn read_through(&mut self, room: &str, last_read: Option<MessageKey>) -> bool {
        let replacement = RoomMarker {
            last_read,
            ..Default::default()
        };
        if self.rooms.get(room) == Some(&replacement) {
            return false;
        }
        self.rooms.insert(room.into(), replacement);
        true
    }

    /// Mark the saved history of a closed room as read when it is next loaded.
    pub fn read_unloaded(&mut self, room: &str) -> bool {
        let replacement = RoomMarker {
            read_saved_history_on_open: true,
            ..Default::default()
        };
        if self.rooms.get(room) == Some(&replacement) {
            return false;
        }
        self.rooms.insert(room.into(), replacement);
        true
    }

    /// Rebuild unread counts from the received history, using arrival order.
    pub fn reconcile<'message, Reply: 'message>(
        &mut self,
        room: &str,
        messages: impl IntoIterator<
            Item = &'message ChatMessage<Reply>,
            IntoIter: DoubleEndedIterator + Clone,
        >,
        own_id: &str,
    ) -> bool {
        let messages = messages.into_iter();
        let last = || messages.clone().next_back().map(MessageKey::from);
        let Some(existing) = self.rooms.get(room) else {
            // A profile created before this feature starts with its saved
            // history read. Only subsequently received messages are new.
            return self.read_through(room, last());
        };
        if existing.read_saved_history_on_open {
            return self.read_through(room, last());
        }
        let mut replacement = existing.clone();
        let start = existing
            .first_unread
            .as_ref()
            .and_then(|key| messages.clone().position(|message| key.matches(message)))
            .or_else(|| {
                existing
                    .last_read
                    .as_ref()
                    .and_then(|key| messages.clone().position(|message| key.matches(message)))
                    .map(|index| index + 1)
            })
            .unwrap_or(0);
        let mut unread = messages
            .clone()
            .skip(start)
            .filter(|message| message.author != own_id && !message.is_deleted());
        replacement.first_unread = unread.next().map(MessageKey::from);
        replacement.unread = if replacement.first_unread.is_some() {
            1 + unread.count() as u64
        } else {
            0
        };
        if replacement.unread == 0 {
            replacement.last_read = last();
        }
        if replacement == *existing {
            return false;
        }
        self.rooms.insert(room.into(), replacement);
        true
    }
}
