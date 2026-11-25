use super::MessageKey;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

const MAX_ACTIVE_REACTIONS: usize = 1_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ReactionEmoji {
    ThumbsUp,
    Heart,
    Laugh,
    Surprise,
    Sad,
    Fire,
}

#[cfg(test)]
impl ReactionEmoji {
    pub(crate) const ALL: [Self; 6] = [
        Self::ThumbsUp,
        Self::Heart,
        Self::Laugh,
        Self::Surprise,
        Self::Sad,
        Self::Fire,
    ];
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::ThumbsUp => "👍 Нравится",
            Self::Heart => "❤ Сердце",
            Self::Laugh => "😄 Смех",
            Self::Surprise => "😮 Удивление",
            Self::Sad => "😢 Грусть",
            Self::Fire => "🔥 Огонь",
        }
    }
    pub(crate) fn symbol(self) -> &'static str {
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
pub(crate) struct ReactionChange {
    pub(crate) target: MessageKey,
    pub(crate) emoji: ReactionEmoji,
    pub(crate) enabled: bool,
}

impl ReactionChange {
    pub(crate) fn is_valid(&self) -> bool {
        self.target.is_valid()
    }
}

/// Each authenticated actor owns one boolean per message/emoji, never a count delta.
#[derive(Default)]
pub(crate) struct ReactionBook {
    messages: HashMap<MessageKey, HashMap<ReactionEmoji, HashSet<String>>>,
    active_count: usize,
}

impl ReactionBook {
    pub(crate) fn actors(
        &self,
        target: &MessageKey,
        emoji: ReactionEmoji,
    ) -> Option<&HashSet<String>> {
        self.messages.get(target)?.get(&emoji)
    }

    pub(crate) fn contains(&self, target: &MessageKey, emoji: ReactionEmoji, actor: &str) -> bool {
        self.actors(target, emoji)
            .is_some_and(|actors| actors.contains(actor))
    }

    pub(crate) fn set(&mut self, actor: &str, change: &ReactionChange) -> anyhow::Result<bool> {
        anyhow::ensure!(
            actor.len() <= 64 && actor.parse::<iroh::EndpointId>().is_ok() && change.is_valid(),
            "Некорректная реакция"
        );
        if change.enabled {
            if self.contains(&change.target, change.emoji, actor) {
                return Ok(false);
            }
            anyhow::ensure!(
                self.active_count < MAX_ACTIVE_REACTIONS,
                "Достигнут предел локальной истории реакций"
            );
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

    #[cfg(test)]
    pub(crate) fn retain_messages(&mut self, retained: &HashSet<MessageKey>) {
        self.messages.retain(|key, _| retained.contains(key));
        self.active_count = self
            .messages
            .values()
            .flat_map(HashMap::values)
            .map(HashSet::len)
            .sum();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn identity(byte: u8) -> String {
        iroh::SecretKey::from_bytes(&[byte; 32])
            .public()
            .to_string()
    }
    fn change(enabled: bool) -> ReactionChange {
        ReactionChange {
            target: serde_json::from_value(
                serde_json::json!({"author":identity(1),"id":crate::identifiers::random_id()}),
            )
            .unwrap(),
            emoji: ReactionEmoji::Fire,
            enabled,
        }
    }
    #[test]
    fn duplicate_delivery_and_removal_never_increment_or_remove_another_actor() {
        let mut book = ReactionBook::default();
        let mut change = change(true);
        assert!(book.set(&identity(2), &change).unwrap());
        assert!(!book.set(&identity(2), &change).unwrap());
        book.set(&identity(3), &change).unwrap();
        assert_eq!(book.actors(&change.target, change.emoji).unwrap().len(), 2);
        change.enabled = false;
        book.set(&identity(2), &change).unwrap();
        assert!(!book.set(&identity(2), &change).unwrap());
        assert!(book.contains(&change.target, change.emoji, &identity(3)));
        assert!(!book.contains(&change.target, change.emoji, &identity(2)));
    }
    #[test]
    fn invalid_keys_and_unknown_payload_fields_are_rejected() {
        let mut book = ReactionBook::default();
        let change = change(true);
        assert!(book.set("not-a-public-key", &change).is_err());
        let mut json = serde_json::to_value(change).unwrap();
        json["actor"] = serde_json::json!(identity(3));
        assert!(serde_json::from_value::<ReactionChange>(json).is_err());
    }
}
