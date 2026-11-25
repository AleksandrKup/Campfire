use super::MessageKey;
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    time::{Duration, Instant},
};

const MAX_ACTIVE_REACTIONS: usize = 1_000_000;

pub(crate) use campfire_domain::chat::reactions::ReactionEmoji;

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
    pub(crate) fn is_empty(&self) -> bool {
        self.messages.is_empty()
    }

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

const MAX_PENDING_REACTIONS: usize = 4096;
const PENDING_LIFETIME: Duration = Duration::from_secs(30);

pub(crate) fn apply_and_save(
    book: &mut ReactionBook,
    actor: &str,
    change: &ReactionChange,
    save: impl FnOnce() -> anyhow::Result<()>,
) -> anyhow::Result<bool> {
    if !book.set(actor, change)? {
        return Ok(false);
    }
    if let Err(error) = save() {
        // A changed boolean had the opposite value before this operation.
        // Restoring it also lets an identical retry reach the journal again.
        book.set(
            actor,
            &ReactionChange {
                enabled: !change.enabled,
                ..change.clone()
            },
        )?;
        return Err(error);
    }
    Ok(true)
}

#[derive(Default)]
pub(crate) struct ReactionState {
    pub(crate) book: ReactionBook,
    pub(crate) writable: bool,
    pending: HashMap<(String, MessageKey, ReactionEmoji), (ReactionChange, Instant)>,
}

impl ReactionState {
    pub(crate) fn defer(&mut self, actor: String, change: ReactionChange) {
        self.pending
            .retain(|_, (_, time)| time.elapsed() < PENDING_LIFETIME);
        let key = (actor, change.target.clone(), change.emoji);
        if self.pending.contains_key(&key) || self.pending.len() < MAX_PENDING_REACTIONS {
            self.pending.insert(key, (change, Instant::now()));
        }
    }

    pub(crate) fn take_pending(&mut self, target: &MessageKey) -> Vec<(String, ReactionChange)> {
        self.pending
            .retain(|_, (_, time)| time.elapsed() < PENDING_LIFETIME);
        let keys: Vec<_> = self
            .pending
            .keys()
            .filter(|(_, key, _)| key == target)
            .cloned()
            .collect();
        keys.into_iter()
            .filter_map(|key| self.pending.remove(&key).map(|(change, _)| (key.0, change)))
            .collect()
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn locked_journal_rolls_back_and_an_identical_removal_retry_survives_reload() {
        use std::{collections::HashSet, fs::OpenOptions, os::windows::fs::OpenOptionsExt};
        use windows::Win32::Storage::FileSystem::FILE_SHARE_READ;
        let directory = crate::storage::initialize().unwrap().chats.join(format!(
            "reaction-retry-{}",
            crate::identifiers::random_id()
        ));
        std::fs::create_dir_all(&directory).unwrap();
        let storage = crate::history::HistoryStorage::new(directory.clone());
        let room_id = "b".repeat(64);
        let actor = iroh::SecretKey::from_bytes(&[2; 32]).public().to_string();
        let target: MessageKey = serde_json::from_value(serde_json::json!({"author":iroh::SecretKey::from_bytes(&[1;32]).public().to_string(),"id":"target"})).unwrap();
        let mut change = ReactionChange {
            target: target.clone(),
            emoji: ReactionEmoji::Fire,
            enabled: true,
        };
        let mut book = ReactionBook::default();
        apply_and_save(&mut book, &actor, &change, || {
            storage.append_reaction(&room_id, &actor, &change, 100)
        })
        .unwrap();
        let path = directory.join("Reactions").join(format!("{room_id}.jsonl"));
        let before = std::fs::read(&path).unwrap();
        let locked = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ.0)
            .open(&path)
            .unwrap();
        change.enabled = false;
        assert!(
            apply_and_save(&mut book, &actor, &change, || storage
                .append_reaction(&room_id, &actor, &change, 101))
            .is_err()
        );
        assert!(book.contains(&target, change.emoji, &actor));
        assert_eq!(std::fs::read(&path).unwrap(), before);
        drop(locked);
        assert!(
            apply_and_save(&mut book, &actor, &change, || storage
                .append_reaction(&room_id, &actor, &change, 102))
            .unwrap()
        );
        assert!(!book.contains(&target, change.emoji, &actor));
        let loaded = storage
            .load_reactions(&room_id, &HashSet::from([target.clone()]))
            .unwrap();
        assert!(!loaded.book.contains(&target, change.emoji, &actor));
        assert!(
            !apply_and_save(&mut book, &actor, &change, || panic!(
                "A saved duplicate must not append again"
            ))
            .unwrap()
        );
    }
    #[test]
    fn out_of_order_text_applies_only_latest_actor_state_and_expires_missing_targets() {
        let target: MessageKey = serde_json::from_value(serde_json::json!({"author":iroh::SecretKey::from_bytes(&[1;32]).public().to_string(),"id":"target"})).unwrap();
        let mut state = ReactionState::default();
        let change = ReactionChange {
            target: target.clone(),
            emoji: ReactionEmoji::Fire,
            enabled: true,
        };
        state.defer("first".into(), change.clone());
        state.defer(
            "first".into(),
            ReactionChange {
                enabled: false,
                ..change.clone()
            },
        );
        state.defer("second".into(), change.clone());
        let pending = state.take_pending(&target);
        assert_eq!(pending.len(), 2);
        assert!(
            pending
                .iter()
                .any(|(actor, change)| actor == "first" && !change.enabled)
        );
        assert!(
            pending
                .iter()
                .any(|(actor, change)| actor == "second" && change.enabled)
        );
        assert!(state.take_pending(&target).is_empty());
        state.defer("first".into(), change);
        for (_, time) in state.pending.values_mut() {
            *time = Instant::now() - PENDING_LIFETIME;
        }
        assert!(state.take_pending(&target).is_empty());
    }
}
