//! Persistent chat drafts and selected channel of an open room.

use campfire_domain::chat::channels::TextChannel;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RoomDraftSnapshot {
    pub selected: TextChannel,
    pub texts: [String; TextChannel::ALL.len()],
}

#[derive(Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ChatDrafts(HashMap<String, String>);

impl ChatDrafts {
    pub fn restore_room(&self, room_id: &str, selected: TextChannel) -> RoomDraftSnapshot {
        RoomDraftSnapshot {
            selected,
            texts: TextChannel::ALL.map(|channel| self.text(&channel.scope(room_id))),
        }
    }

    pub fn remember_room(&mut self, room_id: &str, drafts: RoomDraftSnapshot) -> bool {
        let mut changed = false;
        for (channel, text) in TextChannel::ALL.into_iter().zip(drafts.texts) {
            changed |= self.remember(&channel.scope(room_id), &text);
        }
        changed
    }

    pub fn text(&self, room_id: &str) -> String {
        self.0.get(room_id).cloned().unwrap_or_default()
    }
    pub fn remember(&mut self, room_id: &str, text: &str) -> bool {
        if text.is_empty() {
            return self.0.remove(room_id).is_some();
        }
        if self.0.get(room_id).is_some_and(|saved| saved == text) {
            return false;
        }
        self.0.insert(room_id.to_owned(), text.to_owned());
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn restoring_room_drafts_keeps_rooms_and_channels_separate() {
        let mut drafts = ChatDrafts::default();
        drafts.remember("room-a", "  Незаконченная фраза\n");
        drafts.remember("room-b", "Другой разговор");
        drafts.remember(&TextChannel::Games.scope("room-a"), "Games draft");
        drafts.remember(&TextChannel::Media.scope("room-a"), "Media draft");
        let room = drafts.restore_room("room-a", TextChannel::Games);
        assert_eq!(room.selected, TextChannel::Games);
        assert_eq!(
            room.texts,
            ["  Незаконченная фраза\n", "Games draft", "Media draft"]
        );
        assert!(drafts.remember_room("room-a", RoomDraftSnapshot::default()));
        assert_eq!(
            drafts.restore_room("room-a", TextChannel::General).texts,
            ["", "", ""]
        );
        assert_eq!(
            drafts.restore_room("room-b", TextChannel::General).texts,
            ["Другой разговор", "", ""]
        );
    }
}
