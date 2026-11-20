use super::Campfire;
use crate::chat::{
    MessageKey,
    reactions::{ReactionBook, ReactionChange, ReactionEmoji},
};
use crate::networking::room::{self, Command};
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

const MAX_PENDING_REACTIONS: usize = 4096;
const PENDING_LIFETIME: Duration = Duration::from_secs(30);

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
            .load_reactions(room_id, &self.chat.seen)
        {
            Ok(loaded) => {
                self.chat.reactions.book = loaded.book;
                self.chat.reactions.writable = true;
                if loaded.skipped_records > 0 {
                    self.status = format!(
                        "Пропущено повреждённых записей реакций: {}",
                        loaded.skipped_records
                    );
                }
            }
            Err(error) => {
                eprintln!("reaction history: {error:#}");
                self.status = "История реакций недоступна; существующий файл сохранён".into();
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
            "Сообщение недоступно для реакции"
        );
        let handle = self
            .room
            .handle
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("Нет подключения к комнате"))?;
        handle
            .commands
            .try_send(Command::Reaction(change))
            .map_err(|_| anyhow::anyhow!("Не удалось отправить реакцию; повторите попытку"))?;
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
        let Some(message) = self
            .chat
            .messages
            .iter()
            .find(|message| change.target.matches(message))
        else {
            self.chat.reactions.defer(actor, change);
            return;
        };
        if message.is_deleted() {
            return;
        }
        let received_at = room::timestamp().max(
            self.chat
                .received_at
                .get(&change.target)
                .copied()
                .unwrap_or(message.timestamp),
        );
        match self.chat.reactions.book.set(&actor, &change) {
            Ok(true) => {
                if let Some(room_id) = &self.room.id
                    && let Err(error) =
                        self.history_storage
                            .append_reaction(room_id, &actor, &change, received_at)
                {
                    eprintln!("reaction history: {error:#}");
                    self.status = "Не удалось сохранить реакцию".into();
                }
            }
            Ok(false) => {}
            Err(error) => self.status = error.to_string(),
        }
    }

    pub(super) fn apply_pending_reactions(&mut self, target: &MessageKey) {
        for (actor, change) in self.chat.reactions.take_pending(target) {
            self.receive_reaction(actor, change);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
