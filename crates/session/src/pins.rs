use campfire_domain::chat::identity::MessageKey;
use serde::{Deserialize, Serialize};

const MAX_PINNED_MESSAGES: usize = 1_000;

/// Local references only: edits and deletion always resolve against current history.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct PinnedMessages(Vec<PinnedMessage>);

#[derive(Clone, Serialize, Deserialize)]
pub struct PinnedMessage {
    room_id: String,
    pub(crate) key: MessageKey,
}

impl PinnedMessages {
    pub fn contains(&self, room_id: &str, key: &MessageKey) -> bool {
        self.0
            .iter()
            .any(|pin| pin.room_id == room_id && pin.key == *key)
    }

    pub fn in_room(&self, room_id: &str) -> impl Iterator<Item = &PinnedMessage> {
        self.0
            .iter()
            .rev()
            .filter(move |pin| pin.room_id == room_id)
    }

    pub fn set(&mut self, room_id: &str, key: MessageKey, pinned: bool) -> anyhow::Result<()> {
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
