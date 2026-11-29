use super::Campfire;
use crate::call_states::CallTarget;
use crate::desktop_notifications::{Delivery, Kind};
use crate::localization::tr;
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

    pub(super) fn poll_friend_notifications(&mut self) {
        let now = Instant::now();
        let Some(desktop) = &self.desktop else {
            return;
        };
        if !self
            .friend_notifications
            .begin_poll(self.settings.desktop_notifications.friends_online, now)
        {
            return;
        }
        let room_friends = crate::ui::friend_views::friends_visible_through_room(
            &self.settings.friends,
            &self.friend_online,
            &self.friend_presences,
            &self.room.members,
            &self.room.own_id,
        );
        self.friend_notifications.retain(|id| {
            self.settings
                .friends
                .iter()
                .any(|friend| friend.address.id == id)
        });
        let silent = self.call.incoming_call.is_some()
            || !self.settings.profile_presence.mode.allows_ringtone();
        for friend in &self.settings.friends {
            let id = friend.address.id.to_string();
            let online = self.friend_online.get(&id) == Some(&true) || room_friends.contains(&id);
            if self
                .friend_notifications
                .observe(friend.address.id, online, silent, now)
            {
                let name: String = friend
                    .name
                    .chars()
                    .filter(|character| !character.is_control())
                    .take(40)
                    .collect();
                let avatar = self
                    .friend_avatars
                    .images
                    .image(&id)
                    .and_then(|avatar| avatar.rgba());
                if desktop.notify_with_avatar(&name, tr!(friend_is_now_online), avatar.as_ref()) {
                    // Both notification types share the same native tray slot.
                    self.desktop_notifications.should_dismiss(true);
                }
            }
        }
    }

    pub(super) fn notify_message(&mut self, message: &crate::networking::room::ChatMessage) {
        if message.is_deleted()
            || (message.text.trim().is_empty() && !message.has_files() && message.media.is_none())
        {
            return;
        }
        let content: String = if !message.text.is_empty() {
            crate::chat::mentions::display_text(&message.text, &self.mention_names())
                .chars()
                .take(180)
                .collect()
        } else if message.has_files() {
            tr!(files_3, message.files().count())
        } else {
            tr!(image_sent).into()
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

    pub(super) fn notify_incoming_call(&mut self, target: &CallTarget, name: &str) {
        let Some(desktop) = &self.desktop else {
            return;
        };
        let preferences = self.settings.desktop_notifications;
        let Some(body) = self.desktop_notifications.prepare(
            preferences,
            Kind::Call,
            Delivery {
                focused: desktop.is_focused(),
                do_not_disturb: !self.settings.profile_presence.mode.allows_ringtone(),
                own_message: false,
            },
            tr!(someone_is_calling_you),
            Instant::now(),
        ) else {
            return;
        };

        if preferences.show_content {
            let title: String = name
                .chars()
                .filter(|character| !character.is_control())
                .take(40)
                .collect();
            let title = if title.trim().is_empty() {
                "Campfire"
            } else {
                &title
            };
            let avatar = match target {
                CallTarget::Contact(id) => self.friend_avatars.images.image(id),
                CallTarget::RoomPeer(id) => self.room.avatars.image(id).or_else(|| {
                    self.settings
                        .friends
                        .iter()
                        .find(|friend| &friend.room_peer == id)
                        .and_then(|friend| {
                            self.friend_avatars
                                .images
                                .image(&friend.address.id.to_string())
                        })
                }),
            }
            .and_then(|avatar| avatar.rgba());
            let _ = desktop.notify_with_avatar(title, &body, avatar.as_ref());
        } else {
            let _ = desktop.notify(&body);
        }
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
