//! Room history ports used by the desktop and room event adapters.

use campfire_domain::chat::retention::RetentionPeriod;
use retention::CleanupEvent;
use std::error::Error;

pub mod archive;
pub mod retention;

pub type HistoryError = Box<dyn Error + Send + Sync>;

pub trait RetentionSettings {
    fn load_period(&self) -> Result<RetentionPeriod, HistoryError>;
    fn save_period(&self, period: RetentionPeriod) -> Result<(), HistoryError>;
}

/// All rooms share the same writer. A restart is safe only when it is idle.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HistoryWriteState {
    Idle,
    Writing,
    Retrying,
    Full,
}

pub trait RoomHistory: Send + Sync {
    type Message;
    type Key;
    type Record;
    type Row;
    type Timeline;

    fn build_timeline(&self, room: &str) -> Result<Self::Timeline, HistoryError>;
    fn timeline_rows(
        &self,
        room: &str,
        rows: &[Self::Row],
    ) -> Result<Vec<Self::Record>, HistoryError>;

    /// Scan records in storage order without materializing the entire room.
    fn visit(&self, room: &str, consume: &mut dyn FnMut(Self::Record)) -> Result<(), HistoryError>;

    fn write_state(&self) -> HistoryWriteState;
    /// Make a final attempt on the session worker without waiting for the retry timer.
    fn flush_pending_messages(&self) -> bool;
    fn message_is_pending(&self, room: &str, key: &Self::Key) -> bool;

    /// Record a message or queue an ordered retry. A committed write returns its offset.
    fn queue_message(&self, room: &str, message: &Self::Message, received_at: u64) -> Option<u64>;
}

pub trait ReactionHistory: Send + Sync {
    type Key;
    type Change;
    type Reactions;

    fn load_reactions_matching(
        &self,
        room: &str,
        known: &dyn Fn(&Self::Key) -> bool,
    ) -> Result<Self::Reactions, HistoryError>;

    fn append_reaction(
        &self,
        room: &str,
        actor: &str,
        change: &Self::Change,
        received_at: u64,
    ) -> Result<(), HistoryError>;
}

pub trait MessageChangeJob {
    type Event;

    fn poll(&self) -> Option<Self::Event>;
}

/// A running cleanup task. Stopping it waits for any current archive replacement.
pub trait CleanupJob {
    fn poll(&self) -> Result<Option<CleanupEvent>, HistoryError>;
    fn stop_and_drain(self: Box<Self>) -> Vec<CleanupEvent>;
}

pub trait CleanupHistory: Send + Sync {
    fn clean_history(
        &self,
        period: RetentionPeriod,
        rooms: Option<Vec<String>>,
        excluded_room: Option<String>,
    ) -> Result<Box<dyn CleanupJob>, HistoryError>;
}

pub trait HistoryJobs: CleanupHistory {
    type Change;
    type SaveEvent;

    fn save_message_change(
        &self,
        room: String,
        author: String,
        change: Self::Change,
    ) -> Result<Box<dyn MessageChangeJob<Event = Self::SaveEvent>>, HistoryError>;
}
