use super::MessageKey;
use serde::{Deserialize, Serialize};

const MAX_PINNED_MESSAGES: usize = 1_000;

/// Local references only: edits and deletion always resolve against current history.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub(crate) struct PinnedMessages(Vec<PinnedMessage>);

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct PinnedMessage {
    pub(crate) room_id: String,
    pub(crate) key: MessageKey,
}

#[cfg(test)]
impl PinnedMessage {
    pub(crate) fn resolve<'history>(
        &self,
        messages: &'history [crate::chat::ChatMessage],
    ) -> Option<&'history crate::chat::ChatMessage> {
        messages
            .iter()
            .find(|message| self.key.matches(message) && !message.is_deleted())
    }
}

impl PinnedMessages {
    pub(crate) fn contains(&self, room_id: &str, key: &MessageKey) -> bool {
        self.0
            .iter()
            .any(|pin| pin.room_id == room_id && pin.key == *key)
    }

    pub(crate) fn in_room(&self, room_id: &str) -> impl Iterator<Item = &PinnedMessage> {
        self.0
            .iter()
            .rev()
            .filter(move |pin| pin.room_id == room_id)
    }

    pub(crate) fn set(
        &mut self,
        room_id: &str,
        key: MessageKey,
        pinned: bool,
    ) -> anyhow::Result<()> {
        if !pinned {
            self.0
                .retain(|pin| pin.room_id != room_id || pin.key != key);
        } else if !self.contains(room_id, &key) {
            anyhow::ensure!(
                self.0.len() < MAX_PINNED_MESSAGES,
                "Сохранено 1000 закреплений. Снимите ненужное закрепление перед добавлением нового"
            );
            self.0.push(PinnedMessage {
                room_id: room_id.to_owned(),
                key,
            });
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(author: &str) -> MessageKey {
        serde_json::from_value(serde_json::json!({"author": author, "id": "same-id"})).unwrap()
    }

    #[test]
    fn pins_are_idempotent_and_scoped_to_room_and_author() {
        let mut pins = PinnedMessages::default();
        for _ in 0..2 {
            pins.set("room-a", key("one"), true).unwrap();
        }
        pins.set("room-b", key("one"), true).unwrap();
        pins.set("room-a", key("two"), true).unwrap();
        assert_eq!(pins.in_room("room-a").count(), 2);
        pins.set("room-a", key("one"), false).unwrap();
        assert!(!pins.contains("room-a", &key("one")));
        assert!(pins.contains("room-a", &key("two")));
        assert!(pins.contains("room-b", &key("one")));
    }

    #[test]
    fn pins_roundtrip_without_copying_message_contents() {
        let mut pins = PinnedMessages::default();
        pins.set("room-a", key("one"), true).unwrap();
        let json = serde_json::to_string(&pins).unwrap();
        assert!(!json.contains("text"));
        let restored: PinnedMessages = serde_json::from_str(&json).unwrap();
        assert!(restored.contains("room-a", &key("one")));
    }

    #[test]
    fn a_pin_tracks_edits_and_does_not_restore_deleted_or_expired_contents() {
        use crate::chat::revisions::MessageOperation;
        let mut messages = vec![serde_json::from_value::<crate::chat::ChatMessage>(
            serde_json::json!({"id":"1".repeat(32), "author":"aa".repeat(32), "name":"Synthetic", "text":"Before", "timestamp":1})
        ).unwrap()];
        let pin = PinnedMessage {
            room_id: "room".into(),
            key: MessageKey::from(&messages[0]),
        };
        let author = messages[0].author.clone();
        let edit = crate::chat::revisions::new_message_change(
            &messages[0],
            &author,
            MessageOperation::Edit {
                text: "After".into(),
            },
        )
        .unwrap();
        edit.apply_to(&author, &mut messages[0]).unwrap();
        assert_eq!(pin.resolve(&messages).unwrap().text, "After");
        let deletion = crate::chat::revisions::new_message_change(
            &messages[0],
            &author,
            MessageOperation::Delete,
        )
        .unwrap();
        deletion.apply_to(&author, &mut messages[0]).unwrap();
        assert!(pin.resolve(&messages).is_none());
        messages.clear();
        assert!(pin.resolve(&messages).is_none());
    }

    #[test]
    fn reaching_the_limit_does_not_discard_existing_pins_or_prevent_removal() {
        let mut pins = PinnedMessages::default();
        for index in 0..MAX_PINNED_MESSAGES {
            pins.set(&format!("room-{index}"), key("one"), true)
                .unwrap();
        }
        assert!(pins.set("extra-room", key("one"), true).is_err());
        pins.set("room-0", key("one"), true).unwrap();
        assert!(pins.contains("room-0", &key("one")));
        pins.set("room-0", key("one"), false).unwrap();
        pins.set("extra-room", key("one"), true).unwrap();
    }
}
