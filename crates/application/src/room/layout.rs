//! Persistent ordering and pinning preferences for call tiles.

use crate::session::{QueueUnavailable, SessionId};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

/// A screen share and its owner's voice tile have separate positions.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TileKey {
    Stream(String),
    Person(String),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum TileRef<'a> {
    Stream(&'a str),
    Person(&'a str),
}

impl TileKey {
    pub fn borrowed(&self) -> TileRef<'_> {
        match self {
            Self::Stream(id) => TileRef::Stream(id),
            Self::Person(id) => TileRef::Person(id),
        }
    }
}

impl TileRef<'_> {
    pub fn to_owned(self) -> TileKey {
        match self {
            Self::Stream(id) => TileKey::Stream(id.into()),
            Self::Person(id) => TileKey::Person(id.into()),
        }
    }
}

#[derive(Clone, Debug)]
pub enum Request {
    Room { session: SessionId, change: Change },
    SetStreamsOnly(bool),
}

#[derive(Clone, Debug)]
pub enum Change {
    TogglePin {
        key: TileKey,
        visible: Vec<TileKey>,
    },
    Move {
        key: TileKey,
        neighbour: TileKey,
        visible: Vec<TileKey>,
    },
    Reset,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Queue(QueueUnavailable),
    RoomUnavailable,
    TileUnavailable,
    Persist,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    Room {
        session: SessionId,
        layout: CallLayout,
    },
    StreamsOnly(bool),
    Failed(Error),
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CallLayout {
    order: Vec<TileKey>,
    pinned: HashSet<TileKey>,
}

impl CallLayout {
    pub fn is_pinned(&self, key: &TileKey) -> bool {
        self.pinned.contains(key)
    }

    pub fn is_pinned_ref(&self, key: TileRef<'_>) -> bool {
        self.pinned.iter().any(|saved| saved.borrowed() == key)
    }

    pub fn arrange<T>(&self, tiles: &mut [T], key: impl Fn(&T) -> TileKey) {
        tiles.sort_by_cached_key(|tile| self.rank(key(tile).borrowed()));
    }

    pub fn rank(&self, key: TileRef<'_>) -> (bool, usize) {
        (
            !self.is_pinned_ref(key),
            self.order
                .iter()
                .position(|saved| saved.borrowed() == key)
                .unwrap_or(usize::MAX),
        )
    }

    pub fn apply(&mut self, change: Change) -> Result<(), Error> {
        match change {
            Change::TogglePin { key, visible } if visible.contains(&key) => {
                self.toggle_pin(key, &visible)
            }
            Change::Move {
                key,
                neighbour,
                visible,
            } => {
                if !self.move_relative(&key, &neighbour, &visible) {
                    return Err(Error::TileUnavailable);
                }
            }
            Change::Reset => *self = Self::default(),
            Change::TogglePin { .. } => return Err(Error::TileUnavailable),
        }
        Ok(())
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
