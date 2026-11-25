use super::Campfire;
use crate::chat::channels::TextChannel;
use crate::localization::tr;
use std::time::Instant;

impl Campfire {
    pub(super) fn select_text_channel(&mut self, channel: TextChannel) {
        let Some(room_id) = self.room.id.clone() else {
            return;
        };
        self.voice_page = false;
        self.friends_page = false;
        if self.chat.channel == channel {
            return;
        }
        self.remember_draft();
        self.chat.channel = channel;
        self.chat.draft = self.settings.drafts.text(&channel.scope(&room_id));
        self.chat.reply_to = None;
        self.chat.media_picker.reset_room();
        self.chat.history_search.reset_room();
        self.chat.attachments.reset_room();
        self.chat.pinned_messages_open = false;
        self.chat.mention_query.clear();
        self.chat.message_scroll_target = None;
        self.chat.message_highlight = None;
        self.chat.read_suspended_until =
            Some(Instant::now() + std::time::Duration::from_millis(300));
        self.settings
            .selected_text_channels
            .insert(room_id, channel);
        self.settings_changed_at = Some(Instant::now());
    }

    pub(super) fn reveal_pending_message_channel(&mut self) {
        let Some(target) = self.chat.message_scroll_target.as_ref() else {
            return;
        };
        let channel = self
            .chat
            .timeline
            .index
            .as_ref()
            .and_then(|index| index.location(target))
            .map(|(channel, _)| channel)
            .or_else(|| {
                self.chat
                    .messages
                    .iter()
                    .find(|message| target.matches(message))
                    .map(|message| message.channel)
            });
        let Some(channel) = channel else {
            if self.chat.timeline.index.is_some() {
                self.chat.message_scroll_target = None;
                self.status = tr!(message_is_missing_from_local_history).into();
            }
            return;
        };
        if channel == self.chat.channel {
            return;
        }
        let target = self.chat.message_scroll_target.take();
        let highlight = self.chat.message_highlight.take();
        self.select_text_channel(channel);
        self.chat.message_scroll_target = target;
        self.chat.message_highlight = highlight;
    }

    pub(super) fn reconcile_room_unread(&mut self, room_id: &str) -> bool {
        let mut changed = false;
        for channel in TextChannel::ALL {
            if let Some(index) = &self.chat.timeline.index {
                changed |= self.settings.read_markers.reconcile_rows(
                    &channel.scope(room_id),
                    index.rows(channel),
                    &self.chat.history_own_id,
                );
                continue;
            }
            changed |= self.settings.read_markers.reconcile(
                &channel.scope(room_id),
                self.chat
                    .messages
                    .iter()
                    .filter(|message| message.channel == channel),
                &self.chat.history_own_id,
            );
        }
        changed
    }

    pub(super) fn room_unread_count(&self, room_id: &str) -> u64 {
        TextChannel::ALL.iter().fold(0_u64, |count, channel| {
            count.saturating_add(self.settings.read_markers.count(&channel.scope(room_id)))
        })
    }
}
