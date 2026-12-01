//! Bind the archive port to authenticated transport messages.

use crate::chat::{
    ChatMessage, MessageKey, reactions::valid_reaction_author, replies::ReplyReference,
    revisions::MessageChange,
};
use campfire_application::history::{HistoryJobs, ReactionHistory, RoomHistory};
use campfire_domain::chat::reactions::ReactionChange;
use campfire_infrastructure::history::rooms::{self, LoadedReactions, Row};
use std::{path::PathBuf, sync::Arc};

pub use rooms::Index;
pub type HistoryStorage = rooms::HistoryStorage<ReplyReference>;
type HistoryRecord = rooms::HistoryRecord<ReplyReference>;
pub type Startup = rooms::Startup<ReplyReference>;
pub type SaveEvent = rooms::SaveEvent<ReplyReference>;

pub trait RoomArchive:
    RoomHistory<
        Message = ChatMessage,
        Key = MessageKey,
        Record = HistoryRecord,
        Row = Row,
        Timeline = Startup,
    > + ReactionHistory<Key = MessageKey, Change = ReactionChange, Reactions = LoadedReactions>
    + HistoryJobs<Change = MessageChange, SaveEvent = SaveEvent>
{
}

impl RoomArchive for HistoryStorage {}

pub type HistoryService = Arc<dyn RoomArchive>;

pub fn new_storage(directory: PathBuf) -> HistoryStorage {
    HistoryStorage::new(directory, valid_reaction_author)
}

pub fn start(directory: PathBuf) -> Arc<HistoryStorage> {
    Arc::new(new_storage(directory))
}
