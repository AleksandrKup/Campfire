use serde::{Deserialize, Serialize};
use std::collections::HashSet;

/// A screen share and its owner's voice tile have separate positions.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub(super) enum TileKey {
    Stream(String),
    Person(String),
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct CallLayout {
    order: Vec<TileKey>,
    pinned: HashSet<TileKey>,
}

impl CallLayout {
    pub(super) fn is_pinned(&self, key: &TileKey) -> bool {
        self.pinned.contains(key)
    }

    pub(super) fn arrange<T>(&self, tiles: &mut [T], key: impl Fn(&T) -> TileKey) {
        tiles.sort_by_key(|tile| {
            let key = key(tile);
            (
                !self.is_pinned(&key),
                self.order
                    .iter()
                    .position(|saved| saved == &key)
                    .unwrap_or(usize::MAX),
            )
        });
    }

    pub(super) fn toggle_pin(&mut self, key: TileKey, visible: &[TileKey]) {
        self.remember(visible);
        if !self.pinned.remove(&key) {
            self.pinned.insert(key);
        }
    }

    /// Swap visible neighbours within a pin group, preserving hidden tiles.
    pub(super) fn move_relative(
        &mut self,
        key: &TileKey,
        neighbour: &TileKey,
        visible: &[TileKey],
    ) -> bool {
        if key == neighbour || self.is_pinned(key) != self.is_pinned(neighbour) {
            return false;
        }
        if !visible.contains(key) || !visible.contains(neighbour) {
            return false;
        }
        self.remember(visible);
        let position = self.order.iter().position(|saved| saved == key).unwrap();
        let neighbour_position = self
            .order
            .iter()
            .position(|saved| saved == neighbour)
            .unwrap();
        self.order.swap(position, neighbour_position);
        true
    }

    fn remember(&mut self, visible: &[TileKey]) {
        for key in visible {
            if !self.order.contains(key) {
                self.order.push(key.clone());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn person(name: &str) -> TileKey {
        TileKey::Person(name.into())
    }

    #[test]
    fn layout_survives_storage_and_reconnection_in_a_different_member_order() {
        let original = vec![
            TileKey::Stream("friend".into()),
            person("friend"),
            person("other"),
        ];
        let mut layout = CallLayout::default();
        layout.toggle_pin(original[1].clone(), &original);
        assert!(layout.move_relative(&original[2], &original[0], &original));
        let restored: CallLayout =
            serde_json::from_slice(&serde_json::to_vec(&layout).unwrap()).unwrap();
        let mut reconnected = vec![
            person("other"),
            person("friend"),
            TileKey::Stream("friend".into()),
            person("new"),
        ];
        restored.arrange(&mut reconnected, Clone::clone);
        assert_eq!(
            reconnected,
            vec![
                person("friend"),
                person("other"),
                TileKey::Stream("friend".into()),
                person("new")
            ]
        );
    }

    #[test]
    fn hidden_tiles_keep_their_position_and_pin_groups_cannot_be_crossed() {
        let all = vec![person("first"), person("hidden"), person("last")];
        let mut layout = CallLayout::default();
        layout.remember(&all);
        assert!(layout.move_relative(&all[2], &all[0], &[all[0].clone(), all[2].clone()]));
        let mut visible_again = all.clone();
        layout.arrange(&mut visible_again, Clone::clone);
        assert_eq!(
            visible_again,
            vec![person("last"), person("hidden"), person("first")]
        );
        layout.toggle_pin(all[2].clone(), &all);
        assert!(!layout.move_relative(&all[0], &all[2], &all));
        assert!(!layout.move_relative(&all[0], &person("absent"), &all));
    }
}
