use super::Campfire;
use crate::call_states::CallTarget;
use crate::desktop_notifications::{Delivery, Kind};
use crate::localization::tr;
use crate::profile_avatar::ProfileAvatar;
use std::time::Instant;

impl Campfire {
    fn prepare_desktop_notification(
        &mut self,
        kind: Kind,
        preview: &str,
        own_message: bool,
        conversation_visible: bool,
    ) -> Option<String> {
        let desktop = self.desktop.as_ref()?;
        self.desktop_notifications.prepare(
            self.settings.desktop_notifications,
            kind,
            Delivery {
                focused: desktop.is_focused() && conversation_visible,
                do_not_disturb: !self.settings.profile_presence.mode.allows_ringtone(),
                own_message,
            },
            preview,
            Instant::now(),
        )
    }

    fn show_desktop_notification(
        &self,
        sender: Option<(&str, Option<ProfileAvatar>)>,
        body: &str,
    ) -> bool {
        let Some(desktop) = &self.desktop else {
            return false;
        };
        let (name, avatar) = sender.unwrap_or_default();
        let name: String = name
            .chars()
            .filter(|character| !character.is_control())
            .take(40)
            .collect();
        let title = if name.trim().is_empty() {
            "Campfire"
        } else {
            &name
        };
        let avatar = avatar.and_then(|avatar| avatar.rgba());
        desktop.notify_with_avatar(title, body, avatar.as_ref())
    }

    fn room_notification_avatar(&self, peer: &str) -> Option<ProfileAvatar> {
        self.room.avatars.image(peer).or_else(|| {
            let friend = self
                .settings
                .friends
                .iter()
                .find(|friend| friend.room_peer == peer)?;
            self.friend_avatars
                .images
                .image(&friend.address.id.to_string())
        })
    }

    pub(super) fn poll_friend_notifications(&mut self) {
        let now = Instant::now();
        if self.desktop.is_none() {
            return;
        }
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
                let avatar = self.friend_avatars.images.image(&id);
                if self.show_desktop_notification(
                    Some((&friend.name, avatar)),
                    tr!(friend_is_now_online),
                ) {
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
        let (kind, preview) = if crate::chat::mentions::addresses(&message.text, &self.room.own_id)
        {
            (
                Kind::Mention,
                tr!(mention_notification_preview, content = content),
            )
        } else {
            (Kind::Message, content)
        };
        let conversation_visible = message.channel == self.chat.channel
            && !self.friends_page
            && !self.fullscreen
            && self.call_chat_is_visible()
            && !self.settings_dialog
            && !self.room_dialog
            && !self.share_dialog;
        let Some(body) = self.prepare_desktop_notification(
            kind,
            &preview,
            message.author == self.room.own_id,
            conversation_visible,
        ) else {
            return;
        };
        let sender = self.settings.desktop_notifications.show_content.then(|| {
            (
                message.name.as_str(),
                self.room_notification_avatar(&message.author),
            )
        });
        self.show_desktop_notification(sender, &body);
    }

    pub(super) fn notify_incoming_call(&mut self, target: &CallTarget, name: &str) {
        let Some(body) =
            self.prepare_desktop_notification(Kind::Call, tr!(someone_is_calling_you), false, true)
        else {
            return;
        };
        let sender = self.settings.desktop_notifications.show_content.then(|| {
            let avatar = match target {
                CallTarget::Contact(id) => self.friend_avatars.images.image(id),
                CallTarget::RoomPeer(id) => self.room_notification_avatar(id),
            };
            (name, avatar)
        });
        self.show_desktop_notification(sender, &body);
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
