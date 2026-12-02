//! Reactions in the active room. The desktop adapter owns actor identities.

use super::room_actions::MessageTarget;
use crate::session::QueueUnavailable;
pub use campfire_domain::chat::reactions::ReactionEmoji;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReactionRequest {
    pub target: MessageTarget,
    pub emoji: ReactionEmoji,
    pub enabled: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReactionCount {
    pub emoji: ReactionEmoji,
    pub count: usize,
    pub own: bool,
    /// Authenticated member keys, resolved to display names by the presentation.
    pub actors: Vec<String>,
}

pub type ReactionSummary = Vec<ReactionCount>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReactionUpdate {
    pub target: MessageTarget,
    pub summary: ReactionSummary,
    /// An echo of a reaction submitted by the local actor.
    pub local: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReactionError {
    Queue(QueueUnavailable),
    Unavailable,
    HistoryUnavailable,
    Persist,
}
