use super::identity::MessageKey;
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    fmt,
};

const MAX_ACTIVE_REACTIONS: usize = 1_000_000;

/// The reaction vocabulary shared by room messages and the local journal.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReactionEmoji {
    ThumbsUp,
    Heart,
    Laugh,
    Surprise,
    Sad,
    Fire,
}

impl ReactionEmoji {
    pub const ALL: [Self; 6] = [
        Self::ThumbsUp,
        Self::Heart,
        Self::Laugh,
        Self::Surprise,
        Self::Sad,
        Self::Fire,
    ];

    pub const fn symbol(self) -> &'static str {
        match self {
            Self::ThumbsUp => "👍",
            Self::Heart => "❤",
            Self::Laugh => "😄",
            Self::Surprise => "😮",
            Self::Sad => "😢",
            Self::Fire => "🔥",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReactionChange {
    pub target: MessageKey,
    pub emoji: ReactionEmoji,
    pub enabled: bool,
}

impl ReactionChange {
    pub fn is_valid(&self, valid_author: impl FnOnce(&str) -> bool) -> bool {
        self.target.is_valid(valid_author)
    }

    /// The transport supplies the authenticated actor and its identity validator.
    pub fn is_valid_for(&self, actor: &str, valid_author: impl Fn(&str) -> bool) -> bool {
        actor.len() <= 64 && valid_author(actor) && self.is_valid(valid_author)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReactionError {
    InvalidReaction,
    CapacityReached,
}

impl fmt::Display for ReactionError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::InvalidReaction => "Некорректная реакция",
            Self::CapacityReached => "Достигнут предел локальной истории реакций",
        })
    }
}

impl std::error::Error for ReactionError {}

/// Each authenticated actor owns one boolean per message and emoji.
#[derive(Default)]
pub struct ReactionBook {
    messages: HashMap<MessageKey, HashMap<ReactionEmoji, HashSet<String>>>,
    active_count: usize,
}

impl ReactionBook {
    pub fn is_empty(&self) -> bool {
        self.messages.is_empty()
    }

    pub fn actors(&self, target: &MessageKey, emoji: ReactionEmoji) -> Option<&HashSet<String>> {
        self.messages.get(target)?.get(&emoji)
    }

    pub fn contains(&self, target: &MessageKey, emoji: ReactionEmoji, actor: &str) -> bool {
        self.actors(target, emoji)
            .is_some_and(|actors| actors.contains(actor))
    }

    /// Returns whether the actor's state changed. Repeated deliveries are idempotent.
    pub fn set(
        &mut self,
        actor: &str,
        change: &ReactionChange,
        valid_author: impl Fn(&str) -> bool,
    ) -> Result<bool, ReactionError> {
        if !change.is_valid_for(actor, valid_author) {
            return Err(ReactionError::InvalidReaction);
        }
        if change.enabled {
            if self.contains(&change.target, change.emoji, actor) {
                return Ok(false);
            }
            if self.active_count >= MAX_ACTIVE_REACTIONS {
                return Err(ReactionError::CapacityReached);
            }
            self.messages
                .entry(change.target.clone())
                .or_default()
                .entry(change.emoji)
                .or_default()
                .insert(actor.to_owned());
            self.active_count += 1;
            return Ok(true);
        }
        let Some(reactions) = self.messages.get_mut(&change.target) else {
            return Ok(false);
        };
        let removed = reactions
            .get_mut(&change.emoji)
            .is_some_and(|actors| actors.remove(actor));
        if removed {
            self.active_count -= 1;
            if reactions.get(&change.emoji).is_some_and(HashSet::is_empty) {
                reactions.remove(&change.emoji);
            }
            if reactions.is_empty() {
                self.messages.remove(&change.target);
            }
        }
        Ok(removed)
    }
}
