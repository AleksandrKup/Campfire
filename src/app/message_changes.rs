use super::Campfire;
use crate::{
    chat::{
        MessageKey,
        revisions::{MessageChange, MessageOperation},
    },
    history::message_changes::{MessageChangeJob, SaveEvent},
    networking::room::{ChatMessage, Command},
};
use anyhow::{Result, ensure};
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

mod dialogs;
#[cfg(test)]
mod tests;
const MAX_PENDING_CHANGES: usize = 64;

struct EditForm {
    room_id: String,
    key: MessageKey,
    text: String,
    focus_text: bool,
    saving: bool,
    error: Option<String>,
}
struct DeleteConfirmation {
    room_id: String,
    key: MessageKey,
    saving: bool,
    error: Option<String>,
}
struct PendingChange {
    room_id: String,
    author: String,
    change: MessageChange,
    local: bool,
}
struct ActiveChange {
    pending: PendingChange,
    job: MessageChangeJob,
}
struct PendingPublish {
    room_id: String,
    change: MessageChange,
}

#[derive(Default)]
pub(super) struct MessageChangesState {
    editing: Option<EditForm>,
    deleting: Option<DeleteConfirmation>,
    pending: VecDeque<PendingChange>,
    active: Option<ActiveChange>,
    publications: VecDeque<PendingPublish>,
    retry_after: Option<Instant>,
}

impl MessageChangesState {
    pub(super) fn has_dialog(&self) -> bool {
        self.editing.is_some() || self.deleting.is_some()
    }
    pub(super) fn close_dialogs(&mut self) {
        self.editing = None;
        self.deleting = None;
    }
    pub(super) fn dialog_error(&mut self, error: &str) {
        if let Some(form) = &mut self.editing {
            form.saving = false;
            form.error = Some(error.into());
        }
        if let Some(form) = &mut self.deleting {
            form.saving = false;
            form.error = Some(error.into());
        }
    }

    fn finish_dialog(&mut self, pending: &PendingChange) {
        if self.editing.as_ref().is_some_and(|form| {
            form.room_id == pending.room_id
                && form
                    .key
                    .matches_id(&pending.author, &pending.change.message_id)
        }) {
            self.editing = None;
        }
        if self.deleting.as_ref().is_some_and(|form| {
            form.room_id == pending.room_id
                && form
                    .key
                    .matches_id(&pending.author, &pending.change.message_id)
        }) {
            self.deleting = None;
        }
    }

    fn failed(&mut self, pending: &PendingChange, error: &str) {
        if !pending.local {
            return;
        }
        if let Some(form) = &mut self.editing
            && form.room_id == pending.room_id
            && form
                .key
                .matches_id(&pending.author, &pending.change.message_id)
        {
            form.saving = false;
            form.error = Some(error.into());
        }
        if let Some(form) = &mut self.deleting
            && form.room_id == pending.room_id
            && form
                .key
                .matches_id(&pending.author, &pending.change.message_id)
        {
            form.saving = false;
            form.error = Some(error.into());
        }
    }
}

impl Campfire {
    pub(super) fn message_change_target(&self) -> Option<&MessageKey> {
        self.message_changes
            .editing
            .as_ref()
            .map(|form| &form.key)
            .or_else(|| self.message_changes.deleting.as_ref().map(|form| &form.key))
    }
    fn own_message_for_change(&self, room_id: &str, key: &MessageKey) -> Result<&ChatMessage> {
        ensure!(
            self.room.id.as_deref() == Some(room_id) && self.room.handle.is_some(),
            "Сначала подключись к этой комнате"
        );
        let message = self
            .chat
            .messages
            .iter()
            .find(|message| key.matches(message))
            .ok_or_else(|| anyhow::anyhow!("Сообщение больше не доступно"))?;
        ensure!(
            message.author == self.room.own_id,
            "Можно изменять только свои сообщения"
        );
        ensure!(!message.is_deleted(), "Сообщение уже удалено");
        Ok(message)
    }

    pub(super) fn begin_message_edit(&mut self, room_id: String, key: MessageKey) -> Result<()> {
        let text = self.own_message_for_change(&room_id, &key)?.text.clone();
        self.message_changes.close_dialogs();
        self.message_changes.editing = Some(EditForm {
            room_id,
            key,
            text,
            focus_text: true,
            saving: false,
            error: None,
        });
        Ok(())
    }
    pub(super) fn begin_message_delete(&mut self, room_id: String, key: MessageKey) -> Result<()> {
        self.own_message_for_change(&room_id, &key)?;
        self.message_changes.close_dialogs();
        self.message_changes.deleting = Some(DeleteConfirmation {
            room_id,
            key,
            saving: false,
            error: None,
        });
        Ok(())
    }

    pub(super) fn submit_message_change(
        &mut self,
        room_id: String,
        key: MessageKey,
        operation: MessageOperation,
    ) -> Result<()> {
        ensure!(
            self.message_changes.pending.len() + self.message_changes.publications.len()
                < MAX_PENDING_CHANGES,
            "Очередь сохранения и отправки сообщений заполнена. Повтори действие позже"
        );
        let message = self.own_message_for_change(&room_id, &key)?;
        let change = MessageChange::new(message, &self.room.own_id, operation)?;
        let mut preview = message.clone();
        change.apply_to(&self.room.own_id, &mut preview)?;
        self.queue_message_change(PendingChange {
            room_id,
            author: self.room.own_id.clone(),
            change,
            local: true,
        })?;
        if let Some(form) = &mut self.message_changes.editing {
            form.saving = true;
            form.error = None;
        }
        if let Some(form) = &mut self.message_changes.deleting {
            form.saving = true;
            form.error = None;
        }
        Ok(())
    }

    fn queue_message_change(&mut self, pending: PendingChange) -> Result<()> {
        ensure!(
            self.message_changes.pending.len() < MAX_PENDING_CHANGES,
            "Очередь сохранения сообщений заполнена. Повтори действие позже"
        );
        self.message_changes.pending.push_back(pending);
        Ok(())
    }

    pub(super) fn receive_message_change(&mut self, author: String, change: MessageChange) {
        let Some(room_id) = self.room.id.clone() else {
            return;
        };
        let message = self
            .chat
            .messages
            .iter()
            .find(|message| message.author == author && message.id == change.message_id);
        let known = if let Some(message) = message {
            matches!(change.apply_to(&author, &mut message.clone()), Ok(true))
        } else {
            change.validate().is_ok()
                && self
                    .chat
                    .timeline
                    .index
                    .as_ref()
                    .and_then(|index| {
                        index.row(&MessageKey::from_parts(&author, &change.message_id))
                    })
                    .is_some_and(|row| !row.deleted)
        };
        if !known {
            return;
        }
        if let Err(error) = self.queue_message_change(PendingChange {
            room_id,
            author,
            change,
            local: false,
        }) {
            self.status = error.to_string();
        }
    }

    pub(super) fn receive_message_snapshot(&mut self, message: ChatMessage) {
        if let Ok(Some(change)) = MessageChange::from_snapshot(&message) {
            self.receive_message_change(message.author, change);
        }
    }

    fn apply_saved_message_change(&mut self, pending: PendingChange, saved: ChatMessage) {
        if pending.local
            && saved.is_deleted()
            && self.room.id.as_ref() == Some(&pending.room_id)
            && let Some(handle) = &self.room.handle
        {
            handle.uploads.revoke_message(&saved.id);
        }
        self.all_history.invalidate();
        if self.chat.history_room.as_ref() == Some(&pending.room_id) {
            if saved.is_deleted() {
                self.chat
                    .automatic_images
                    .forget(&saved, &self.chat.downloads);
            }
            self.chat.timeline.invalidate_reads();
            if saved.is_deleted()
                && let Some(index) = &mut self.chat.timeline.index
            {
                index.mark_deleted(&crate::chat::MessageKey::from(&saved));
            }
            if let Some(message) = self
                .chat
                .messages
                .iter_mut()
                .find(|message| message.author == saved.author && message.id == saved.id)
            {
                if saved.is_deleted() {
                    for attachment in message.files() {
                        self.chat.attachments.forget_image(&attachment.id);
                    }
                }
                let _ = message.merge_revision(&saved);
            }
            if saved.is_deleted()
                && self
                    .chat
                    .reply_to
                    .as_ref()
                    .is_some_and(|reply| reply.points_to(&saved.author, &saved.id))
            {
                self.chat.reply_to = None;
            }
            self.chat.history_search.invalidate_messages();
            self.chat.attachments.invalidate_messages();
            if saved.is_deleted() {
                self.chat
                    .media_picker
                    .remove_message_texture(&MessageKey::from(&saved));
            }
            if self.reconcile_room_unread(&pending.room_id) {
                self.settings_changed_at.get_or_insert_with(Instant::now);
            }
        }
        if pending.local {
            self.message_changes.finish_dialog(&pending);
            if let Ok(Some(change)) = MessageChange::from_snapshot(&saved) {
                if let Some(previous) =
                    self.message_changes
                        .publications
                        .iter_mut()
                        .find(|previous| {
                            previous.room_id == pending.room_id
                                && previous.change.message_id == change.message_id
                        })
                {
                    previous.change = change;
                } else {
                    self.message_changes.publications.push_back(PendingPublish {
                        room_id: pending.room_id,
                        change,
                    });
                }
            }
        }
    }

    pub(super) fn poll_message_changes(&mut self) {
        if let Some(event) = self
            .message_changes
            .active
            .as_ref()
            .and_then(|active| active.job.poll())
        {
            let active = self
                .message_changes
                .active
                .take()
                .expect("Completed history job exists");
            match event {
                SaveEvent::Saved(message) => {
                    self.apply_saved_message_change(active.pending, *message)
                }
                SaveEvent::Failed(error) => {
                    self.message_changes.failed(&active.pending, &error);
                    self.status = error;
                }
            }
        }
        if self.message_changes.active.is_none()
            && let Some(pending) = self.message_changes.pending.pop_front()
        {
            match MessageChangeJob::start(
                self.history_storage.clone(),
                pending.room_id.clone(),
                pending.author.clone(),
                pending.change.clone(),
            ) {
                Ok(job) => self.message_changes.active = Some(ActiveChange { pending, job }),
                Err(error) => {
                    let error = format!("Не удалось начать сохранение сообщения: {error:#}");
                    self.message_changes.failed(&pending, &error);
                    self.status = error;
                }
            }
        }
        self.publish_message_changes();
    }

    fn publish_message_changes(&mut self) {
        if self
            .message_changes
            .retry_after
            .is_some_and(|retry| Instant::now() < retry)
        {
            return;
        }
        while let Some(pending) = self.message_changes.publications.front() {
            if self.room.id.as_ref() != Some(&pending.room_id) || self.room.handle.is_none() {
                self.status = "Изменение сохранено на этом ПК. Комната отключена, друзьям правка не отправлена".into();
                self.message_changes.publications.pop_front();
                continue;
            }
            let handle = self
                .room
                .handle
                .as_ref()
                .expect("Connected room has a handle");
            match handle
                .commands
                .try_send(Command::ChangeMessage(pending.change.clone()))
            {
                Ok(()) => {
                    self.message_changes.publications.pop_front();
                }
                Err(tokio::sync::mpsc::error::TrySendError::Full(_)) => {
                    self.message_changes.retry_after =
                        Some(Instant::now() + Duration::from_secs(1));
                    break;
                }
                Err(tokio::sync::mpsc::error::TrySendError::Closed(_)) => {
                    self.status =
                        "Изменение сохранено на этом ПК, но соединение с комнатой закрыто".into();
                    self.message_changes.publications.pop_front();
                }
            }
        }
    }
}
