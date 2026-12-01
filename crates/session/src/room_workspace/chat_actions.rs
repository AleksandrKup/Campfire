use super::{Controller, Output, Session};
use crate::{
    chat::{
        ChatMessage, MessageKey,
        revisions::{MessageChange, MessageOperation},
    },
    profile_settings::Settings,
};
use campfire_application::{
    chat::room_actions::{
        ChatAction, ChatActionError, ChatActionResult, MessageTarget, PinPreview, PinScope,
    },
    history::MessageChangeJob,
    room::{RoomEvent, notice::Notice},
    session::QueueUnavailable,
};
use campfire_infrastructure::storage::{JsonSaveOutcome, save_json_with_outcome};
use campfire_networking::{
    history::{HistoryService, SaveEvent},
    room::Command,
};
use std::{
    collections::{HashMap, VecDeque},
    path::Path,
};

const MAX_PENDING_CHANGES: usize = 64;

#[derive(Default)]
pub(super) struct Changes {
    pending: VecDeque<PendingChange>,
    active: Option<ActiveChange>,
    publications: VecDeque<MessageChange>,
}

struct PendingChange {
    author: String,
    change: MessageChange,
    local: bool,
}

struct ActiveChange {
    local: bool,
    job: Box<dyn MessageChangeJob<Event = SaveEvent>>,
}

impl Controller {
    pub(super) fn apply_chat_action(&mut self, action: ChatAction) {
        let result = self.chat_action(action);
        match result {
            Ok(Some(result)) => self.output.send(RoomEvent::ChatAction(Ok(result))),
            Err(error) => self.output.send(RoomEvent::ChatAction(Err(error))),
            Ok(None) => {}
        }
    }

    fn chat_action(
        &mut self,
        action: ChatAction,
    ) -> Result<Option<ChatActionResult>, ChatActionError> {
        let session = self.room.as_mut().ok_or(ChatActionError::NotConnected)?;
        let room = session.room.as_ref().ok_or(ChatActionError::NotConnected)?;
        match action {
            ChatAction::Edit { target, mut text } => {
                text.truncate(text.trim_end().len());
                if text.is_empty() {
                    return Err(ChatActionError::InvalidChange);
                }
                session.prepare_change(&self.history, &target, MessageOperation::Edit { text })?;
                Ok(None)
            }
            ChatAction::Delete(target) => {
                session.prepare_change(&self.history, &target, MessageOperation::Delete)?;
                Ok(None)
            }
            ChatAction::SetPin {
                scope,
                target,
                pinned,
            } => {
                if scope == PinScope::Shared && !room.can_manage_shared_pins {
                    return Err(ChatActionError::PinPermission);
                }
                let key = key(&target);
                if pinned && !session.index.row(&key).is_some_and(|row| !row.deleted) {
                    return Err(ChatActionError::Unavailable);
                }
                if scope == PinScope::Shared {
                    session
                        .connection
                        .commands()
                        .try_send(Command::SetSharedPin { key, pinned })
                        .map_err(ChatActionError::Queue)?;
                    return Ok(None);
                }
                set_personal_pin(
                    &self.paths.settings,
                    &mut self.settings,
                    &room.id,
                    key,
                    pinned,
                )?;
                Ok(Some(ChatActionResult::PinChanged {
                    scope,
                    target,
                    pinned,
                }))
            }
            ChatAction::LoadPins(scope) => {
                let keys = match scope {
                    PinScope::Personal => self
                        .settings
                        .pinned_messages
                        .in_room(&room.id)
                        .map(|pin| &pin.key)
                        .collect(),
                    PinScope::Shared => session.shared_pins.iter().collect(),
                };
                let pins = session.load_pins(&self.history, &room.id, keys)?;
                Ok(Some(ChatActionResult::Pins { scope, pins }))
            }
        }
    }
}

impl Session {
    fn prepare_change(
        &mut self,
        history: &HistoryService,
        target: &MessageTarget,
        operation: MessageOperation,
    ) -> Result<(), ChatActionError> {
        let room = self.room.as_ref().ok_or(ChatActionError::NotConnected)?;
        if target.author_id != self.own_id {
            return Err(ChatActionError::InvalidChange);
        }
        if self.message_changes.pending.len() + self.message_changes.publications.len()
            >= MAX_PENDING_CHANGES
        {
            return Err(ChatActionError::Queue(QueueUnavailable::Full));
        }
        let target_key = key(target);
        let row = self
            .index
            .row(&target_key)
            .filter(|row| !row.deleted)
            .ok_or(ChatActionError::Unavailable)?;
        let mut current = history
            .timeline_rows(&room.id, std::slice::from_ref(row))
            .map_err(history_failure)?
            .into_iter()
            .map(|record| record.message)
            .find(|message| target_key.matches(message) && !message.is_deleted())
            .ok_or(ChatActionError::Unavailable)?;
        let change = crate::chat::revisions::new_message_change(&current, &self.own_id, operation)
            .and_then(|change| {
                change.apply_to(&self.own_id, &mut current)?;
                Ok(change)
            })
            .map_err(|error| {
                eprintln!("validate local message change: {error}");
                ChatActionError::InvalidChange
            })?;
        self.message_changes.pending.push_back(PendingChange {
            author: self.own_id.clone(),
            change,
            local: true,
        });
        Ok(())
    }

    pub(super) fn queue_change(&mut self, author: String, change: MessageChange) {
        if self.message_changes.pending.len() < MAX_PENDING_CHANGES
            && self
                .index
                .row(&MessageKey::from_parts(&author, &change.message_id))
                .is_some()
        {
            self.message_changes.pending.push_back(PendingChange {
                author,
                change,
                local: false,
            });
        }
    }

    pub(super) fn poll_changes(
        &mut self,
        history: &HistoryService,
        output: &Output<RoomEvent>,
    ) -> Option<campfire_application::room::TextChannel> {
        let mut deleted_channel = None;
        if let Some((local, event)) = self
            .message_changes
            .active
            .as_ref()
            .and_then(|active| active.job.poll().map(|event| (active.local, event)))
        {
            self.message_changes.active = None;
            match event {
                SaveEvent::Saved(message) => {
                    deleted_channel = message.is_deleted().then_some(message.channel);
                    self.finish_change(output, *message, local);
                }
                SaveEvent::Failed(error) => report_change_error(output, local, &error),
            }
        }
        if self.message_changes.active.is_none()
            && let Some(room) = &self.room
            && let Some(pending) = self.message_changes.pending.pop_front()
        {
            match history.save_message_change(room.id.clone(), pending.author, pending.change) {
                Ok(job) => {
                    self.message_changes.active = Some(ActiveChange {
                        local: pending.local,
                        job,
                    })
                }
                Err(error) => report_change_error(output, pending.local, error.as_ref()),
            }
        }
        self.publish_changes(output);
        deleted_channel
    }

    fn finish_change(&mut self, output: &Output<RoomEvent>, message: ChatMessage, local: bool) {
        if message.is_deleted() {
            self.transfers.forget_message(&message);
            self.index.mark_deleted(&MessageKey::from(&message));
            if local {
                self.connection.revoke_uploads(&message.id);
            }
        }
        if local {
            match MessageChange::from_snapshot(&message) {
                Ok(Some(change)) => self.message_changes.publications.push_back(change),
                Ok(None) => output.send(RoomEvent::ChatAction(Err(ChatActionError::Persist))),
                Err(error) => report_change_error(output, local, error),
            }
        }
        output.send(RoomEvent::Message(self.message_view(message)));
    }

    fn publish_changes(&mut self, output: &Output<RoomEvent>) {
        while let Some(change) = self.message_changes.publications.front() {
            let result = self
                .connection
                .commands()
                .try_send_with(&mut || Command::ChangeMessage(change.clone()));
            if result == Err(QueueUnavailable::Full) {
                break;
            }
            self.message_changes.publications.pop_front();
            output.send(RoomEvent::ChatAction(
                result
                    .map(|()| ChatActionResult::Changed)
                    .map_err(ChatActionError::Queue),
            ));
        }
    }

    fn load_pins(
        &self,
        history: &HistoryService,
        room_id: &str,
        keys: Vec<&MessageKey>,
    ) -> Result<Vec<PinPreview>, ChatActionError> {
        let rows: Vec<_> = keys
            .iter()
            .filter_map(|key| self.index.row(key))
            .filter(|row| !row.deleted)
            .cloned()
            .collect();
        let records = if rows.is_empty() {
            Vec::new()
        } else {
            history
                .timeline_rows(room_id, &rows)
                .map_err(history_failure)?
        };
        let mut messages: HashMap<_, _> = records
            .into_iter()
            .map(|record| record.message)
            .filter(|message| !message.is_deleted())
            .map(|message| (MessageKey::from(&message), self.message_view(message)))
            .collect();
        Ok(keys
            .into_iter()
            .map(|key| PinPreview {
                target: target(key),
                message: messages.remove(key),
            })
            .collect())
    }
}

pub(super) fn target(key: &MessageKey) -> MessageTarget {
    MessageTarget {
        author_id: key.author().into(),
        message_id: key.id().into(),
    }
}

fn key(target: &MessageTarget) -> MessageKey {
    MessageKey::from_parts(&target.author_id, &target.message_id)
}

fn set_personal_pin(
    settings_dir: &Path,
    settings: &mut Settings,
    room_id: &str,
    key: MessageKey,
    pinned: bool,
) -> Result<(), ChatActionError> {
    if settings.pinned_messages.contains(room_id, &key) == pinned {
        return Ok(());
    }
    let previous = settings.pinned_messages.clone();
    settings
        .pinned_messages
        .set(room_id, key, pinned)
        .map_err(|error| history_failure(&error))?;
    match save_json_with_outcome(&settings_dir.join("settings.json"), settings) {
        Ok(JsonSaveOutcome::Saved) => Ok(()),
        Ok(JsonSaveOutcome::BackupRefreshFailed(error)) => {
            eprintln!("message pin backup: {error:#}");
            Ok(())
        }
        Err(error) => {
            settings.pinned_messages = previous;
            Err(history_failure(&error))
        }
    }
}

fn report_change_error(output: &Output<RoomEvent>, local: bool, error: impl std::fmt::Display) {
    let failure = history_failure(error);
    if local {
        output.send(RoomEvent::ChatAction(Err(failure)));
    } else {
        output.send(RoomEvent::Status(Notice::RevisionFailed));
    }
}

fn history_failure(error: impl std::fmt::Display) -> ChatActionError {
    eprintln!("room message operation: {error:#}");
    ChatActionError::Persist
}
