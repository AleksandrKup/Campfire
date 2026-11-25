//! Bind the room archive to the reply metadata and identities used by Iroh.

#[cfg(test)]
#[path = "fixture_archive.rs"]
mod archive;
#[cfg(test)]
mod direct_messages;
#[cfg(test)]
#[path = "fixture_changes.rs"]
mod message_changes;
#[cfg(test)]
#[path = "fixture_pending.rs"]
mod pending;
#[cfg(test)]
#[path = "fixture_reactions.rs"]
mod reactions;
#[cfg(test)]
#[path = "fixture_retention.rs"]
mod retention;
#[cfg(test)]
#[path = "fixture_timeline.rs"]
mod timeline;

#[cfg(test)]
pub(crate) use campfire_networking::history::new_storage;
pub(crate) use campfire_networking::history::{
    HistoryService, Index, RoomArchive as DesktopHistory, SaveEvent, start,
};
