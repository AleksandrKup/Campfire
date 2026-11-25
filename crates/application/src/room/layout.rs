//! Persistent ordering and pinning preferences for call tiles.

use serde::{Deserialize, Serialize};
use std::collections::HashSet;

/// A screen share and its owner's voice tile have separate positions.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TileKey {
    Stream(String),
    Person(String),
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct CallLayout {
    order: Vec<TileKey>,
    pinned: HashSet<TileKey>,
}

impl CallLayout {
    pub fn is_pinned(&self, key: &TileKey) -> bool {
        self.pinned.contains(key)
    }

    pub fn arrange<T>(&self, tiles: &mut [T], key: impl Fn(&T) -> TileKey) {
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

    pub fn toggle_pin(&mut self, key: TileKey, visible: &[TileKey]) {
        self.remember(visible);
        if !self.pinned.remove(&key) {
            self.pinned.insert(key);
        }
    }

    /// Swap visible neighbours within a pin group, preserving hidden tiles.
    pub fn move_relative(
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
