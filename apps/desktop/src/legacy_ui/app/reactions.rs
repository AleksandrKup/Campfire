use super::Campfire;
pub(super) use crate::chat::reactions::ReactionState;
use crate::chat::{
    MessageKey,
    reactions::{ReactionChange, apply_and_save},
};
use crate::localization::tr;
use crate::networking::room::Command;

#[cfg(test)]
mod ui_fixture;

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
