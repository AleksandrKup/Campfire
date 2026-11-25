use super::{
    HistoryRecord, HistoryStorage,
    archive::{ArchiveHit, ArchiveKey, ArchivePage, SearchMatches},
    message_changes::{MessageChangeJob, SaveEvent},
    reactions::LoadedReactions,
    retention::{CleanupEvent, CleanupJob, RetentionPeriod},
    timeline::{Row, Startup},
};
use crate::chat::{ChatMessage, MessageKey, reactions::ReactionChange, revisions::MessageChange};
use anyhow::Error;
use campfire_application::history::{
    CleanupJob as Cleanup, HistoryError, HistoryJobs, MessageChangeJob as Edit, ReactionHistory,
    RoomHistory, archive::ArchiveSearch,
};
use std::{path::PathBuf, sync::Arc};

pub(crate) trait DesktopHistory:
    RoomHistory<
        Message = ChatMessage,
        Key = MessageKey,
        Record = HistoryRecord,
        Row = Row,
        Timeline = Startup,
    > + ReactionHistory<Key = MessageKey, Change = ReactionChange, Reactions = LoadedReactions>
    + ArchiveSearch<
        Message = ChatMessage,
        Matches = SearchMatches,
        Cursor = ArchiveKey,
        Page = ArchivePage,
        Hit = ArchiveHit,
    > + HistoryJobs<Change = MessageChange, SaveEvent = SaveEvent, CleanupEvent = CleanupEvent>
{
}

pub(crate) type HistoryService = Arc<dyn DesktopHistory>;

pub(crate) fn start(directory: PathBuf) -> HistoryService {
    Arc::new(HistoryStorage::new(directory))
}

impl DesktopHistory for HistoryStorage {}

impl RoomHistory for HistoryStorage {
    type Message = ChatMessage;
    type Key = MessageKey;
    type Record = HistoryRecord;
    type Row = Row;
    type Timeline = Startup;

    fn build_timeline(&self, room: &str) -> Result<Self::Timeline, HistoryError> {
        self.build_timeline(room)
            .map_err(Error::into_boxed_dyn_error)
    }

    fn timeline_rows(&self, room: &str, rows: &[Row]) -> Result<Vec<HistoryRecord>, HistoryError> {
        self.timeline_rows(room, rows)
            .map_err(Error::into_boxed_dyn_error)
    }

    fn visit(
        &self,
        room: &str,
        consume: &mut dyn FnMut(HistoryRecord),
    ) -> Result<(), HistoryError> {
        self.visit(room, consume)
            .map_err(Error::into_boxed_dyn_error)
    }

    fn has_pending_messages(&self, room: &str) -> bool {
        self.has_pending_messages(room)
    }

    fn message_is_pending(&self, room: &str, key: &MessageKey) -> bool {
        self.message_is_pending(room, key)
    }

    fn queue_message(&self, room: &str, message: &ChatMessage, received_at: u64) -> Option<u64> {
        self.queue_message(room, message, received_at)
    }
}

impl ReactionHistory for HistoryStorage {
    type Key = MessageKey;
    type Change = ReactionChange;
    type Reactions = LoadedReactions;

    fn load_reactions_matching(
        &self,
        room: &str,
        known: &dyn Fn(&MessageKey) -> bool,
    ) -> Result<LoadedReactions, HistoryError> {
        self.load_reactions_matching(room, known)
            .map_err(Error::into_boxed_dyn_error)
    }

    fn append_reaction(
        &self,
        room: &str,
        actor: &str,
        change: &ReactionChange,
        received_at: u64,
    ) -> Result<(), HistoryError> {
        self.append_reaction(room, actor, change, received_at)
            .map_err(Error::into_boxed_dyn_error)
    }
}

impl HistoryJobs for HistoryStorage {
    type Change = MessageChange;
    type SaveEvent = SaveEvent;
    type CleanupEvent = CleanupEvent;

    fn save_message_change(
        &self,
        room: String,
        author: String,
        change: MessageChange,
    ) -> Result<Box<dyn Edit<Event = SaveEvent>>, HistoryError> {
        Ok(Box::new(
            MessageChangeJob::start(self.clone(), room, author, change)
                .map_err(Error::into_boxed_dyn_error)?,
        ))
    }

    fn clean_history(
        &self,
        period: RetentionPeriod,
        rooms: Option<Vec<String>>,
    ) -> Result<Box<dyn Cleanup<Event = CleanupEvent>>, HistoryError> {
        Ok(Box::new(
            CleanupJob::start(self.clone(), period, rooms).map_err(Error::into_boxed_dyn_error)?,
        ))
    }
}

impl Edit for MessageChangeJob {
    type Event = SaveEvent;

    fn poll(&self) -> Option<SaveEvent> {
        self.poll()
    }
}

impl Cleanup for CleanupJob {
    type Event = CleanupEvent;

    fn poll(&self) -> Result<Option<CleanupEvent>, HistoryError> {
        self.poll().map_err(Error::into_boxed_dyn_error)
    }

    fn stop_and_drain(self: Box<Self>) -> Vec<CleanupEvent> {
        (*self).stop_and_drain()
    }
}
