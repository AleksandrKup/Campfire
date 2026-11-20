use super::Campfire;
use crate::desktop_notifications::{Delivery, Kind};
use std::time::Instant;

impl Campfire {
    fn notify_desktop(
        &mut self,
        kind: Kind,
        preview: &str,
        own_message: bool,
        conversation_visible: bool,
    ) {
        let Some(desktop) = &self.desktop else {
            return;
        };
        if let Some(body) = self.desktop_notifications.prepare(
            self.settings.desktop_notifications,
            kind,
            Delivery {
                focused: desktop.is_focused() && conversation_visible,
                do_not_disturb: !self.settings.profile_presence.mode.allows_ringtone(),
                own_message,
            },
            preview,
            Instant::now(),
        ) {
            // Windows may suppress the display; that must not disrupt the chat.
            let _ = desktop.notify(&body);
        }
    }

    pub(super) fn notify_message(&mut self, message: &crate::networking::room::ChatMessage) {
        if message.is_deleted()
            || (message.text.trim().is_empty()
                && message.attachment.is_none()
                && message.media.is_none())
        {
            return;
        }
        let content: String = if !message.text.is_empty() {
            crate::chat::mentions::display_text(&message.text, &self.mention_names())
                .chars()
                .take(180)
                .collect()
        } else if message.attachment.is_some() {
            "Отправлен файл".into()
        } else {
            "Отправлено изображение".into()
        };
        let name: String = message.name.chars().take(40).collect();
        self.notify_desktop(
            if crate::chat::mentions::addresses(&message.text, &self.room.own_id) {
                Kind::Mention
            } else {
                Kind::Message
            },
            &format!("{name}: {content}"),
            message.author == self.room.own_id,
            message.channel == self.chat.channel
                && !self.friends_page
                && !self.fullscreen
                && self.call_chat_is_visible()
                && !self.settings_dialog
                && !self.room_dialog
                && !self.share_dialog,
        );
    }

    pub(super) fn notify_incoming_call(&mut self, name: &str) {
        let name: String = name.chars().take(40).collect();
        self.notify_desktop(Kind::Call, &format!("Входящий звонок: {name}"), false, true);
    }

    pub(super) fn dismiss_suppressed_notification(&mut self) {
        if let Some(desktop) = &self.desktop
            && self.desktop_notifications.should_dismiss(
                desktop.is_focused()
                    || !self.settings.desktop_notifications.enabled
                    || !self.settings.profile_presence.mode.allows_ringtone(),
            )
        {
            desktop.dismiss_notification();
        }
    }
}
