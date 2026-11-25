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

use crate::chat::{
    ChatMessage, MessageKey, reactions::valid_reaction_author, replies::ReplyReference,
    revisions::MessageChange,
};
use campfire_application::history::{HistoryJobs, ReactionHistory, RoomHistory};
use campfire_domain::chat::reactions::ReactionChange;
use campfire_infrastructure::history::rooms::{self, LoadedReactions, Row};
use std::{path::PathBuf, sync::Arc};

pub(crate) use rooms::{CleanupEvent, CleanupSummary, Index};
pub(crate) type HistoryStorage = rooms::HistoryStorage<ReplyReference>;
type HistoryRecord = rooms::HistoryRecord<ReplyReference>;
pub(crate) type Startup = rooms::Startup<ReplyReference>;
pub(crate) type SaveEvent = rooms::SaveEvent<ReplyReference>;

pub(crate) trait DesktopHistory:
    RoomHistory<
        Message = ChatMessage,
        Key = MessageKey,
        Record = HistoryRecord,
        Row = Row,
        Timeline = Startup,
    > + ReactionHistory<Key = MessageKey, Change = ReactionChange, Reactions = LoadedReactions>
    + HistoryJobs<Change = MessageChange, SaveEvent = SaveEvent, CleanupEvent = CleanupEvent>
{
}

impl DesktopHistory for HistoryStorage {}

pub(crate) type HistoryService = Arc<dyn DesktopHistory>;

pub(crate) fn new_storage(directory: PathBuf) -> HistoryStorage {
    HistoryStorage::new(directory, valid_reaction_author)
}

pub(crate) fn start(directory: PathBuf) -> Arc<HistoryStorage> {
    Arc::new(new_storage(directory))
}
