use super::Campfire;
use crate::chat::{
    MessageKey,
    reactions::{ReactionBook, ReactionChange, ReactionEmoji},
};
use crate::localization::tr;
use crate::networking::room::Command;
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

const MAX_PENDING_REACTIONS: usize = 4096;
const PENDING_LIFETIME: Duration = Duration::from_secs(30);

fn apply_and_save(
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

#[cfg(test)]
mod ui_fixture;

#[derive(Default)]
pub(super) struct ReactionState {
    pub(super) book: ReactionBook,
    pub(super) writable: bool,
    pending: HashMap<(String, MessageKey, ReactionEmoji), (ReactionChange, Instant)>,
}

impl ReactionState {
    fn defer(&mut self, actor: String, change: ReactionChange) {
        self.pending
            .retain(|_, (_, time)| time.elapsed() < PENDING_LIFETIME);
        let key = (actor, change.target.clone(), change.emoji);
        if self.pending.contains_key(&key) || self.pending.len() < MAX_PENDING_REACTIONS {
            self.pending.insert(key, (change, Instant::now()));
        }
    }

    fn take_pending(&mut self, target: &MessageKey) -> Vec<(String, ReactionChange)> {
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

impl Campfire {
    pub(super) fn load_room_reactions(&mut self, room_id: &str) {
        self.chat.reactions = ReactionState::default();
        match self
            .history_storage
            .load_reactions_matching(room_id, &|key| {
                self.chat.timeline.index.as_ref().map_or_else(
                    || self.chat.seen.contains(key),
                    |index| index.location(key).is_some(),
                )
            }) {
            Ok(loaded) => {
                self.chat.reactions.book = loaded.book;
                self.chat.reactions.writable = true;
                if loaded.skipped_records > 0 {
                    self.status = tr!(corrupt_reaction_entries_skipped, loaded.skipped_records);
                }
            }
            Err(error) => {
                eprintln!("reaction history: {error:#}");
                self.status =
                    tr!(reaction_history_is_unavailable_the_existing_file_was_kept).into();
            }
        }
    }

    pub(super) fn set_message_reaction(
        &mut self,
        room_id: &str,
        change: ReactionChange,
    ) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.room.id.as_deref() == Some(room_id)
                && self.chat.history_room.as_deref() == Some(room_id)
                && self.chat.reactions.writable
                && self
                    .chat
                    .messages
                    .iter()
                    .any(|message| change.target.matches(message) && !message.is_deleted()),
            tr!(this_message_is_unavailable_for_reactions)
        );
        let handle = self
            .room
            .handle
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!(tr!(the_room_is_disconnected)))?;
        handle
            .commands()
            .try_send(Command::Reaction(change))
            .map_err(|_| anyhow::anyhow!(tr!(could_not_send_the_reaction_try_again)))?;
        Ok(())
    }

    pub(super) fn receive_reaction(&mut self, actor: String, change: ReactionChange) {
        if !self.chat.reactions.writable
            || !change.is_valid()
            || actor.len() > 64
            || actor.parse::<iroh::EndpointId>().is_err()
        {
            return;
        }
        let indexed = self
            .chat
            .timeline
            .index
            .as_ref()
            .and_then(|index| index.row(&change.target));
        let message = self
            .chat
            .messages
            .iter()
            .find(|message| change.target.matches(message));
        if indexed.is_none() && message.is_none() {
            self.chat.reactions.defer(actor, change);
            return;
        }
        if indexed.is_some_and(|row| row.deleted)
            || message.is_some_and(|message| message.is_deleted())
        {
            return;
        }
        let received_at = crate::clock::timestamp().max(
            self.chat
                .received_at
                .get(&change.target)
                .copied()
                .or_else(|| indexed.map(|row| row.received_at))
                .unwrap_or_else(|| message.map_or(0, |message| message.timestamp)),
        );
        let Some(room_id) = self.room.id.as_deref() else {
            return;
        };
        let storage = &self.history_storage;
        if let Err(error) = apply_and_save(&mut self.chat.reactions.book, &actor, &change, || {
            storage
                .append_reaction(room_id, &actor, &change, received_at)
                .map_err(anyhow::Error::from_boxed)
        }) {
            eprintln!("reaction history: {error:#}");
            self.status = tr!(could_not_save_the_reaction_showing_the_last_saved).into();
        }
    }

    pub(super) fn apply_pending_reactions(&mut self, target: &MessageKey) {
        for (actor, change) in self.chat.reactions.take_pending(target) {
            self.receive_reaction(actor, change);
        }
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
