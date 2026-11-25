use super::{Action, Campfire};
use eframe::egui;
use std::time::Instant;
#[cfg(test)]
mod tests;

impl Campfire {
    pub(super) fn mark_room_read(&mut self, room_id: &str) {
        for channel in crate::chat::channels::TextChannel::ALL {
            self.mark_channel_read(room_id, channel);
        }
    }

    pub(super) fn mark_channel_read(
        &mut self,
        room_id: &str,
        channel: crate::chat::channels::TextChannel,
    ) {
        let scope = channel.scope(room_id);
        let changed = if self.chat.history_room.as_deref() == Some(room_id) {
            if let Some(index) = &self.chat.timeline.index {
                self.settings.read_markers.read_through(
                    &scope,
                    index.rows(channel).last().map(|row| row.key.clone()),
                )
            } else {
                self.settings.read_markers.read_all(
                    &scope,
                    self.chat
                        .messages
                        .iter()
                        .rev()
                        .find(|message| message.channel == channel),
                )
            }
        } else {
            self.settings.read_markers.read_unloaded(&scope)
        };
        if changed {
            self.settings_changed_at.get_or_insert_with(Instant::now);
        }
    }

    pub(super) fn reconcile_unread_after_cleanup(&mut self) {
        if !std::mem::take(&mut self.chat.read_markers_need_reconcile) {
            return;
        }
        if let Some(room_id) = self.chat.history_room.clone()
            && self.reconcile_room_unread(&room_id)
        {
            self.settings_changed_at.get_or_insert_with(Instant::now);
        }
    }

    pub(super) fn draw_unread_banner(&mut self, interface: &mut egui::Ui) {
        let Some(room_id) = self.chat.history_room.clone() else {
            return;
        };
        let scope = self.chat.channel.scope(&room_id);
        let count = self.settings.read_markers.count(&scope);
        if count == 0 {
            return;
        }
        interface.horizontal_wrapped(|interface| {
            interface.strong(format!("Новые сообщения: {count}"));
            if interface.small_button("К первому").clicked()
                && let Some(key) = self.settings.read_markers.first(&scope)
            {
                self.actions.push(Action::JumpToMessage {
                    room_id: room_id.clone(),
                    message_key: key.clone(),
                });
            }
            if interface.small_button("Прочитано").clicked() {
                self.actions.push(Action::MarkChannelRead {
                    room_id: room_id.clone(),
                    channel: self.chat.channel,
                });
            }
        });
    }

    pub(super) fn can_read_chat(&self, interface: &egui::Ui) -> bool {
        let window_visible = interface.input(|input| {
            input.focused
                && !input.viewport().minimized.unwrap_or(false)
                && !input.viewport().occluded.unwrap_or(false)
        });
        window_visible
            && !self.friends_page
            && !self.call_presentation.is_fullscreen()
            && self.call_chat_is_visible()
            && !self.settings_dialog
            && !self.message_changes.has_dialog()
            && !self.share_dialog
            && !self.room_dialog
            && !self.invite_dialog
            && self.profile_card.is_none()
            && self.contact_removal.is_none()
            && self.friend_request.is_none()
            && self.call.selection.is_none()
            && self.call.incoming_call.is_none()
            && !self.missed_calls_dialog
            && self.file_drop.pending.is_none()
            && self.room.admission_requests.is_empty()
            && !self.chat.history_search.is_open()
            && !self.all_history.is_open()
            && !self.chat.attachments.is_open()
            && !egui::Popup::is_any_open(interface.ctx())
    }
}
