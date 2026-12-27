use super::{
    HistoryRecord, HistoryStorage, Reply,
    message_changes::{MessageChangeJob, SaveEvent},
    reactions::LoadedReactions,
    retention::CleanupJob,
    timeline::{Row, Startup},
};
use anyhow::Error;
use campfire_application::history::{
    CleanupHistory, CleanupJob as Cleanup, HistoryError, HistoryJobs, HistoryWriteState,
    MessageChangeJob as Edit, ReactionHistory, RoomHistory, retention::CleanupEvent,
};
use campfire_domain::chat::{
    ChatMessage, identity::MessageKey, reactions::ReactionChange, retention::RetentionPeriod,
    revisions::MessageChange,
};

impl<R: Reply> RoomHistory for HistoryStorage<R> {
    type Message = ChatMessage<R>;
    type Key = MessageKey;
    type Record = HistoryRecord<R>;
    type Row = Row;
    type Timeline = Startup<R>;

    fn build_timeline(&self, room: &str) -> Result<Self::Timeline, HistoryError> {
        self.build_timeline(room)
            .map_err(Error::into_boxed_dyn_error)
    }

    fn timeline_rows(
        &self,
        room: &str,
        rows: &[Row],
    ) -> Result<Vec<HistoryRecord<R>>, HistoryError> {
        self.timeline_rows(room, rows)
            .map_err(Error::into_boxed_dyn_error)
    }

    fn visit(
        &self,
        room: &str,
        consume: &mut dyn FnMut(HistoryRecord<R>),
    ) -> Result<(), HistoryError> {
        self.visit(room, consume)
            .map_err(Error::into_boxed_dyn_error)
    }

    fn write_state(&self) -> HistoryWriteState {
        self.write_state()
    }

    fn flush_pending_messages(&self) -> bool {
        self.retry_pending_messages()
    }

    fn message_is_pending(&self, room: &str, key: &MessageKey) -> bool {
        self.message_is_pending(room, key)
    }

    fn queue_message(&self, room: &str, message: &ChatMessage<R>, received_at: u64) -> Option<u64> {
        self.queue_message(room, message, received_at)
    }
}

impl<R: Reply> ReactionHistory for HistoryStorage<R> {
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

impl<R: Reply> HistoryJobs for HistoryStorage<R> {
    type Change = MessageChange;
    type SaveEvent = SaveEvent<R>;

    fn save_message_change(
        &self,
        room: String,
        author: String,
        change: MessageChange,
    ) -> Result<Box<dyn Edit<Event = SaveEvent<R>>>, HistoryError> {
        Ok(Box::new(
            MessageChangeJob::start(self.clone(), room, author, change)
                .map_err(Error::into_boxed_dyn_error)?,
        ))
    }
}

impl<R: Reply> CleanupHistory for HistoryStorage<R> {
    fn clean_history(
        &self,
        period: RetentionPeriod,
        rooms: Option<Vec<String>>,
        excluded_room: Option<String>,
    ) -> Result<Box<dyn Cleanup>, HistoryError> {
        Ok(Box::new(
            CleanupJob::start_excluding(self.clone(), period, rooms, excluded_room)
                .map_err(Error::into_boxed_dyn_error)?,
        ))
    }
}

impl<R: Reply> Edit for MessageChangeJob<R> {
    type Event = SaveEvent<R>;

    fn poll(&self) -> Option<SaveEvent<R>> {
        self.poll()
    }
}

impl Cleanup for CleanupJob {
    fn poll(&self) -> Result<Option<CleanupEvent>, HistoryError> {
        self.poll().map_err(Error::into_boxed_dyn_error)
    }

    fn stop_and_drain(self: Box<Self>) -> Vec<CleanupEvent> {
        (*self).stop_and_drain()
    }
}
