use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ChatDrafts(HashMap<String, String>);

impl ChatDrafts {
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
    fn room_drafts_survive_reload_without_crossing_rooms() {
        let mut drafts = ChatDrafts::default();
        drafts.remember("room-a", "  Незаконченная фраза\n");
        drafts.remember("room-b", "Другой разговор");
        let mut restored: ChatDrafts =
            serde_json::from_slice(&serde_json::to_vec(&drafts).unwrap()).unwrap();
        assert_eq!(restored.text("room-a"), "  Незаконченная фраза\n");
        assert_eq!(restored.text("room-b"), "Другой разговор");
        assert!(restored.text("new-room").is_empty());
        assert!(restored.remember("room-a", ""));
        assert!(restored.text("room-a").is_empty());
        assert_eq!(restored.text("room-b"), "Другой разговор");
    }
}
