use crate::{chat::MessageKey, networking::room::ChatMessage};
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
pub(crate) struct ReadMarkers {
    rooms: HashMap<String, RoomMarker>,
}

impl ReadMarkers {
    pub(crate) fn contains_room(&self, room: &str) -> bool {
        self.rooms.contains_key(room)
    }

    pub(crate) fn count(&self, room: &str) -> u64 {
        self.rooms.get(room).map_or(0, |marker| marker.unread)
    }
    pub(crate) fn first(&self, room: &str) -> Option<&MessageKey> {
        self.rooms.get(room)?.first_unread.as_ref()
    }

    // The caller has already authenticated and deduplicated this message.
    // Arrival order, rather than the sender's wall clock, defines the marker.
    pub(crate) fn receive(&mut self, room: &str, message: &ChatMessage, own_id: &str) -> bool {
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

    pub(crate) fn read_all(&mut self, room: &str, last_message: Option<&ChatMessage>) -> bool {
        let replacement = RoomMarker {
            last_read: last_message.map(MessageKey::from),
            ..Default::default()
        };
        if self.rooms.get(room) == Some(&replacement) {
            return false;
        }
        self.rooms.insert(room.into(), replacement);
        true
    }

    // An explicit action on a closed room applies to its saved history when
    // that history is next loaded. It is distinct from a read cursor at an
    // empty, already loaded history.
    pub(crate) fn read_unloaded(&mut self, room: &str) -> bool {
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

    pub(crate) fn reconcile<'message>(
        &mut self,
        room: &str,
        messages: impl IntoIterator<Item = &'message ChatMessage>,
        own_id: &str,
    ) -> bool {
        let messages: Vec<_> = messages.into_iter().collect();
        let Some(existing) = self.rooms.get(room) else {
            // A profile created before this feature starts with its saved
            // history read. Only subsequently received messages are new.
            return self.read_all(room, messages.last().copied());
        };
        if existing.read_saved_history_on_open {
            return self.read_all(room, messages.last().copied());
        }
        let mut replacement = existing.clone();
        let start = existing
            .first_unread
            .as_ref()
            .and_then(|key| messages.iter().position(|message| key.matches(message)))
            .or_else(|| {
                existing
                    .last_read
                    .as_ref()
                    .and_then(|key| messages.iter().position(|message| key.matches(message)))
                    .map(|index| index + 1)
            })
            .unwrap_or(0);
        let mut unread = messages[start..]
            .iter()
            .filter(|message| message.author != own_id && !message.is_deleted());
        replacement.first_unread = unread.next().map(|message| MessageKey::from(*message));
        replacement.unread = if replacement.first_unread.is_some() {
            1 + unread.count() as u64
        } else {
            0
        };
        if replacement.unread == 0 {
            replacement.last_read = messages.last().map(|message| MessageKey::from(*message));
        }
        if replacement == *existing {
            return false;
        }
        self.rooms.insert(room.into(), replacement);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn message(author: &str, id: &str, timestamp: u64) -> ChatMessage {
        ChatMessage {
            attachments: Vec::new(),
            image_previews: Default::default(),
            channel: crate::chat::channels::TextChannel::General,
            revision: None,
            id: id.into(),
            author: author.into(),
            name: author.into(),
            text: id.into(),
            timestamp,
            attachment: None,
            media: None,
            reply_to: None,
        }
    }

    #[test]
    fn same_id_from_two_authors_keeps_the_unread_boundary_on_the_correct_message() {
        let first = message("first-author", "same-id", 1);
        let second = message("second-author", "same-id", 2);
        let mut markers = ReadMarkers::default();
        markers.read_all("room", Some(&first));
        markers.receive("room", &second, "self");
        let mut restored: ReadMarkers =
            serde_json::from_slice(&serde_json::to_vec(&markers).unwrap()).unwrap();
        restored.reconcile("room", &[first.clone(), second.clone()], "self");
        assert_eq!(restored.count("room"), 1);
        assert!(restored.first("room").unwrap().matches(&second));
        assert!(!restored.first("room").unwrap().matches(&first));
    }
    #[test]
    fn markers_survive_restart_room_switches_and_sender_clock_changes() {
        let old = message("friend", "old", 100);
        let first = message("friend", "first", 9_000_000);
        let own = message("self", "own", 300);
        let second = message("friend", "second", 1);
        let mut markers = ReadMarkers::default();
        markers.reconcile("room-a", std::slice::from_ref(&old), "self");
        assert_eq!(markers.count("room-a"), 0);
        markers.receive("room-a", &first, "self");
        assert!(!markers.receive("room-a", &own, "self"));
        markers.receive("room-a", &second, "self");
        markers.receive("room-b", &message("other", "same-first-id", 0), "self");
        let mut restored: ReadMarkers =
            serde_json::from_slice(&serde_json::to_vec(&markers).unwrap()).unwrap();
        restored.reconcile("room-a", &[old, first.clone(), own, second.clone()], "self");
        assert_eq!(restored.count("room-a"), 2);
        assert!(restored.first("room-a").unwrap().matches(&first));
        assert_eq!(restored.count("room-b"), 1);
        restored.read_all("room-a", Some(&second));
        assert_eq!(restored.count("room-a"), 0);
        assert!(restored.first("room-a").is_none());
        assert_eq!(restored.count("room-b"), 1);
    }
    #[test]
    fn history_written_before_marker_save_is_recovered_as_unread() {
        let old = message("friend", "read", 100);
        let own = message("self", "own", 200);
        let new = message("friend", "new", 1);
        for initially_empty in [false, true] {
            let mut markers = ReadMarkers::default();
            markers.read_all("room", (!initially_empty).then_some(&old));
            let saved = serde_json::to_vec(&markers).unwrap();
            markers.receive("room", &new, "self");
            // History has reached disk, but the debounced settings write has not.
            let mut restored: ReadMarkers = serde_json::from_slice(&saved).unwrap();
            let mut history = Vec::new();
            if !initially_empty {
                history.push(old.clone());
            }
            history.extend([own.clone(), new.clone()]);
            restored.reconcile("room", &history, "self");
            assert_eq!(restored.count("room"), 1);
            assert!(restored.first("room").unwrap().matches(&new));
            assert!(!restored.reconcile("room", &history, "self"));
        }
    }

    #[test]
    fn an_empty_room_needs_a_saved_initial_cursor_before_its_first_delivery() {
        let mut markers = ReadMarkers::default();
        assert!(!markers.contains_room("room"));
        assert!(markers.reconcile("room", &[], "self"));
        assert!(markers.contains_room("room"));
        assert!(!markers.reconcile("room", &[], "self"));
        let saved_initial_cursor = serde_json::to_vec(&markers).unwrap();
        let mut restored: ReadMarkers = serde_json::from_slice(&saved_initial_cursor).unwrap();
        let first = message("friend", "first", 1);
        restored.reconcile("room", std::slice::from_ref(&first), "self");
        assert_eq!(restored.count("room"), 1);
        assert!(restored.first("room").unwrap().matches(&first));
    }

    #[test]
    fn legacy_import_and_explicit_closed_room_action_read_saved_history_once() {
        let old = message("friend", "old", 100);
        let new = message("friend", "new", 1);
        for explicitly_read in [false, true] {
            let mut markers = ReadMarkers::default();
            if explicitly_read {
                markers.receive("room", &old, "self");
                assert!(markers.read_unloaded("room"));
                assert!(!markers.read_unloaded("room"));
            }
            let mut restored: ReadMarkers =
                serde_json::from_slice(&serde_json::to_vec(&markers).unwrap()).unwrap();
            restored.reconcile("room", std::slice::from_ref(&old), "self");
            assert_eq!(restored.count("room"), 0);
            restored.reconcile("room", &[old.clone(), new.clone()], "self");
            assert_eq!(restored.count("room"), 1);
            assert!(restored.first("room").unwrap().matches(&new));
        }
    }

    #[test]
    fn retained_history_rebases_a_deleted_boundary_without_marking_remaining_messages_read() {
        let old = message("friend", "read", 0);
        let first = message("friend", "unread-1", 1);
        let second = message("friend", "unread-2", 2);
        let mut markers = ReadMarkers::default();
        markers.read_all("room", Some(&old));
        markers.receive("room", &first, "self");
        markers.receive("room", &second, "self");
        markers.reconcile("room", std::slice::from_ref(&second), "self");
        assert_eq!(markers.count("room"), 1);
        assert!(markers.first("room").unwrap().matches(&second));
        markers.reconcile("room", &[], "self");
        assert_eq!(markers.count("room"), 0);
        assert!(markers.first("room").is_none());
    }
}
