use super::{Controller, Output, Session, message_view};
use crate::chat::{
    ChatMessage, MessageKey,
    reactions::{
        ReactionChange, ReactionEmoji, ReactionState, apply_and_save, valid_reaction_author,
    },
};
use campfire_application::{
    chat::{
        room_actions::MessageTarget,
        room_reactions::{
            ReactionCount, ReactionError, ReactionRequest, ReactionSummary, ReactionUpdate,
        },
    },
    history::HistoryWriteState,
    room::{RoomEvent, RoomMessage},
    session::QueueUnavailable,
};
use campfire_networking::{
    history::{HistoryService, Index},
    room::Command,
};

impl Controller {
    pub(super) fn react(&self, request: ReactionRequest) {
        let result = self
            .room
            .as_ref()
            .filter(|session| session.room.is_some())
            .ok_or(ReactionError::Unavailable)
            .and_then(|session| {
                if self.history.write_state() == HistoryWriteState::Full {
                    return Err(ReactionError::Queue(QueueUnavailable::Full));
                }
                session.queue_reaction(request)
            });
        if let Err(error) = result {
            self.output
                .send(RoomEvent::ReactionFailed { error, local: true });
        }
    }
}

impl ReactionState {
    pub(super) fn load_for_room(
        &mut self,
        history: &HistoryService,
        room_id: &str,
        index: &Index,
    ) -> Option<RoomEvent> {
        match history.load_reactions_matching(room_id, &|key| index.location(key).is_some()) {
            Ok(loaded) => {
                self.book = loaded.book;
                self.writable = true;
                (loaded.skipped_records > 0).then_some(RoomEvent::Status(
                    super::Notice::ReactionsSkipped(loaded.skipped_records),
                ))
            }
            Err(error) => {
                eprintln!("reaction history: {error:#}");
                Some(RoomEvent::ReactionFailed {
                    error: ReactionError::HistoryUnavailable,
                    local: false,
                })
            }
        }
    }
}

impl Session {
    pub(super) fn load_reactions(
        &mut self,
        history: &HistoryService,
        room_id: &str,
    ) -> Option<RoomEvent> {
        self.reactions.load_for_room(history, room_id, &self.index)
    }

    fn queue_reaction(&self, request: ReactionRequest) -> Result<(), ReactionError> {
        if !self.reactions.writable {
            return Err(ReactionError::HistoryUnavailable);
        }
        let target = MessageKey::from_parts(&request.target.author_id, &request.target.message_id);
        if !target.is_valid(valid_reaction_author)
            || self.index.row(&target).is_none_or(|row| row.deleted)
        {
            return Err(ReactionError::Unavailable);
        }
        self.connection
            .commands()
            .try_send(Command::Reaction(ReactionChange {
                target,
                emoji: request.emoji,
                enabled: request.enabled,
            }))
            .map_err(ReactionError::Queue)
    }

    pub(super) fn receive_reaction(
        &mut self,
        history: &HistoryService,
        output: &Output<RoomEvent>,
        actor: String,
        change: ReactionChange,
    ) {
        let Some(room) = &self.room else {
            return;
        };
        let local = self.own_id == actor;
        let result = self
            .reactions
            .record(history, &room.id, &self.index, actor, change, local);
        match result {
            Ok(Some(target)) => output.send(RoomEvent::Reactions(ReactionUpdate {
                target: MessageTarget {
                    author_id: target.author().into(),
                    message_id: target.id().into(),
                },
                summary: self.reaction_summary(&target),
                local,
            })),
            Ok(None) => {}
            Err(error) => output.send(RoomEvent::ReactionFailed { error, local }),
        }
    }

    pub(super) fn apply_pending_reactions(
        &mut self,
        history: &HistoryService,
        output: &Output<RoomEvent>,
        target: &MessageKey,
    ) {
        for (actor, change) in self.reactions.take_pending(target) {
            self.receive_reaction(history, output, actor, change);
        }
    }
}

impl ReactionState {
    /// The live room and its retiring event receiver use the same journal rules.
    pub(super) fn record(
        &mut self,
        history: &HistoryService,
        room_id: &str,
        index: &Index,
        actor: String,
        change: ReactionChange,
        local: bool,
    ) -> Result<Option<MessageKey>, ReactionError> {
        if !self.writable {
            return if local {
                Err(ReactionError::HistoryUnavailable)
            } else {
                Ok(None)
            };
        }
        let Some(row) = index.row(&change.target) else {
            if local {
                return Err(ReactionError::Unavailable);
            }
            self.defer(actor, change);
            return Ok(None);
        };
        if row.deleted {
            return if local {
                Err(ReactionError::Unavailable)
            } else {
                Ok(None)
            };
        }
        let received_at = crate::clock::timestamp().max(row.received_at);
        let changed = apply_and_save(&mut self.book, &actor, &change, || {
            history
                .append_reaction(room_id, &actor, &change, received_at)
                .map_err(anyhow::Error::from_boxed)
        })
        .map_err(|error| {
            eprintln!("reaction history: {error:#}");
            ReactionError::Persist
        })?;
        Ok((changed || local).then_some(change.target))
    }
}

impl Session {
    pub(super) fn message_view(&self, message: ChatMessage) -> RoomMessage {
        let summary = if message.is_deleted() || self.reactions.book.is_empty() {
            ReactionSummary::new()
        } else {
            self.reaction_summary(&MessageKey::from(&message))
        };
        message_view(message, &self.own_id, summary)
    }

    fn reaction_summary(&self, key: &MessageKey) -> ReactionSummary {
        ReactionEmoji::ALL
            .iter()
            .filter_map(|&emoji| {
                let actors = self.reactions.book.actors(key, emoji)?;
                Some(ReactionCount {
                    emoji,
                    count: actors.len(),
                    own: actors.contains(&self.own_id),
                    actors: actors.iter().cloned().collect(),
                })
            })
            .collect()
    }
}
