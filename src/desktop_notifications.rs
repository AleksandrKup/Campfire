use crate::localization::tr;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Preferences {
    pub enabled: bool,
    pub messages: bool,
    pub mentions_only: bool,
    pub calls: bool,
    pub show_content: bool,
    pub friends_online: bool,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            enabled: false,
            messages: true,
            mentions_only: false,
            calls: true,
            show_content: false,
            friends_online: false,
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) enum Kind {
    Message,
    Mention,
    Call,
}

pub(crate) struct Delivery {
    pub focused: bool,
    pub do_not_disturb: bool,
    pub own_message: bool,
}

#[derive(Default)]
pub(crate) struct Notifications {
    visible: bool,
    last_message: Option<Instant>,
    last_mention: Option<Instant>,
    last_call: Option<Instant>,
}

impl Notifications {
    pub(crate) fn should_dismiss(&mut self, suppressed: bool) -> bool {
        suppressed && std::mem::replace(&mut self.visible, false)
    }

    pub(crate) fn prepare(
        &mut self,
        preferences: Preferences,
        kind: Kind,
        delivery: Delivery,
        preview: &str,
        now: Instant,
    ) -> Option<String> {
        if !preferences.enabled
            || delivery.focused
            || delivery.do_not_disturb
            || delivery.own_message
        {
            return None;
        }
        let (enabled, previous, generic) = match kind {
            Kind::Message => (
                preferences.messages && !preferences.mentions_only,
                &mut self.last_message,
                tr!(new_message_in_campfire),
            ),
            Kind::Mention => (
                preferences.messages,
                &mut self.last_mention,
                tr!(you_were_mentioned_in_campfire),
            ),
            Kind::Call => (
                preferences.calls,
                &mut self.last_call,
                tr!(incoming_call_in_campfire),
            ),
        };
        if !enabled
            || previous.is_some_and(|previous| {
                now.saturating_duration_since(previous) < Duration::from_secs(5)
            })
        {
            return None;
        }
        *previous = Some(now);
        self.visible = true;
        if preferences.show_content {
            let preview: String = preview
                .chars()
                .filter(|character| !character.is_control())
                .take(240)
                .collect();
            if !preview.trim().is_empty() {
                return Some(preview);
            }
        }
        Some(generic.into())
    }
}

const FRIEND_ONLINE_DELAY: Duration = Duration::from_secs(3);
const FRIEND_OFFLINE_GRACE: Duration = Duration::from_secs(60);
const FRIEND_NOTIFICATION_GAP: Duration = Duration::from_secs(5);
const FRIEND_NOTIFICATION_WINDOW: Duration = Duration::from_secs(30);

#[derive(Default)]
pub(crate) struct FriendNotifications {
    friends: HashMap<iroh::EndpointId, FriendPresence>,
    next_poll: Option<Instant>,
    quiet_until: Option<Instant>,
    last_shown: Option<Instant>,
}

#[derive(Default)]
struct FriendPresence {
    online_since: Option<Instant>,
    offline_since: Option<Instant>,
    notified: bool,
}

impl FriendNotifications {
    pub(crate) fn begin_poll(&mut self, enabled: bool, now: Instant) -> bool {
        if !enabled {
            if self.next_poll.is_some() {
                *self = Self::default();
            }
            return false;
        }
        if self.next_poll.is_some_and(|next| now < next) {
            return false;
        }
        self.next_poll = Some(now + Duration::from_secs(1));
        self.quiet_until
            .get_or_insert(now + Duration::from_secs(10));
        true
    }

    pub(crate) fn retain(&mut self, is_friend: impl Fn(iroh::EndpointId) -> bool) {
        self.friends.retain(|id, _| is_friend(*id));
    }

    pub(crate) fn observe(
        &mut self,
        id: iroh::EndpointId,
        online: bool,
        silent: bool,
        now: Instant,
    ) -> bool {
        if !online {
            if let Some(presence) = self.friends.get_mut(&id) {
                presence.online_since = None;
                let offline_since = *presence.offline_since.get_or_insert(now);
                if now.saturating_duration_since(offline_since) >= FRIEND_OFFLINE_GRACE {
                    self.friends.remove(&id);
                }
            }
            return false;
        }

        let presence = self.friends.entry(id).or_default();
        if presence
            .offline_since
            .take()
            .is_some_and(|since| now.saturating_duration_since(since) >= FRIEND_OFFLINE_GRACE)
        {
            presence.notified = false;
        }
        let online_for = now.saturating_duration_since(*presence.online_since.get_or_insert(now));
        if presence.notified || online_for < FRIEND_ONLINE_DELAY {
            return false;
        }
        if silent
            || self.quiet_until.is_some_and(|until| now < until)
            || online_for >= FRIEND_NOTIFICATION_WINDOW
        {
            presence.notified = true;
            return false;
        }
        if self.last_shown.is_some_and(|previous| {
            now.saturating_duration_since(previous) < FRIEND_NOTIFICATION_GAP
        }) {
            return false;
        }
        presence.notified = true;
        self.last_shown = Some(now);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn friend_notifications_ignore_initial_presence_and_brief_reconnects() {
        let start = Instant::now();
        let at = |seconds| start + Duration::from_secs(seconds);
        let id = iroh::SecretKey::generate().public();
        let mut notifications = FriendNotifications::default();
        assert!(notifications.begin_poll(true, start));
        assert!(!notifications.observe(id, true, false, start));
        assert!(!notifications.observe(id, true, false, at(3)));
        assert!(!notifications.observe(id, false, false, at(20)));
        assert!(!notifications.observe(id, true, false, at(30)));
        assert!(!notifications.observe(id, true, false, at(33)));
        assert!(!notifications.observe(id, false, false, at(40)));
        assert!(!notifications.observe(id, true, false, at(101)));
        assert!(notifications.observe(id, true, false, at(104)));
        assert!(!notifications.observe(id, true, false, at(110)));
        assert!(!notifications.begin_poll(false, at(111)));
        assert!(notifications.begin_poll(true, at(112)));
        assert!(!notifications.observe(id, true, false, at(112)));
        assert!(!notifications.observe(id, true, false, at(115)));
    }

    #[test]
    fn simultaneous_friends_are_spaced_and_quiet_mode_suppresses_delivery() {
        let start = Instant::now();
        let at = |seconds| start + Duration::from_secs(seconds);
        let mut notifications = FriendNotifications::default();
        assert!(notifications.begin_poll(true, start));
        let first = iroh::SecretKey::generate().public();
        let second = iroh::SecretKey::generate().public();
        let quiet = iroh::SecretKey::generate().public();
        for id in [first, second, quiet] {
            assert!(!notifications.observe(id, true, false, at(15)));
        }
        assert!(notifications.observe(first, true, false, at(18)));
        assert!(!notifications.observe(second, true, false, at(18)));
        assert!(!notifications.observe(quiet, true, true, at(18)));
        assert!(notifications.observe(second, true, false, at(23)));
        assert!(!notifications.observe(quiet, true, false, at(28)));
    }

    #[test]
    fn a_blank_sanitized_preview_uses_the_event_text() {
        let mut notifications = Notifications::default();
        let preferences = Preferences {
            enabled: true,
            show_content: true,
            ..Default::default()
        };
        assert_eq!(
            notifications
                .prepare(
                    preferences,
                    Kind::Message,
                    background(),
                    " \u{0000}\n",
                    Instant::now()
                )
                .as_deref(),
            Some("Новое сообщение в Campfire")
        );
    }

    #[test]
    fn mention_delivery_respects_privacy_dnd_and_opt_in_and_has_its_own_rate_limit() {
        let now = Instant::now();
        let mut notifications = Notifications::default();
        let mut preferences = Preferences {
            enabled: true,
            mentions_only: true,
            ..Default::default()
        };
        assert!(
            notifications
                .prepare(
                    preferences,
                    Kind::Message,
                    background(),
                    "Private content",
                    now
                )
                .is_none()
        );
        for delivery in [
            Delivery {
                do_not_disturb: true,
                ..background()
            },
            Delivery {
                own_message: true,
                ..background()
            },
            Delivery {
                focused: true,
                ..background()
            },
        ] {
            assert!(
                notifications
                    .prepare(preferences, Kind::Mention, delivery, "Private content", now)
                    .is_none()
            );
        }
        assert_eq!(
            notifications
                .prepare(
                    preferences,
                    Kind::Mention,
                    background(),
                    "Private content",
                    now
                )
                .as_deref(),
            Some("Вас упомянули в Campfire")
        );
        assert!(
            notifications
                .prepare(
                    preferences,
                    Kind::Mention,
                    background(),
                    "Private content",
                    now
                )
                .is_none()
        );
        preferences.enabled = false;
        assert!(
            notifications
                .prepare(
                    preferences,
                    Kind::Mention,
                    background(),
                    "Private content",
                    now + Duration::from_secs(10)
                )
                .is_none()
        );
    }
    fn background() -> Delivery {
        Delivery {
            focused: false,
            do_not_disturb: false,
            own_message: false,
        }
    }

    #[test]
    fn notifications_are_opt_in_and_private_unless_content_is_explicitly_enabled() {
        let mut notifications = Notifications::default();
        let now = Instant::now();
        let mut preferences = Preferences::default();
        assert!(
            notifications
                .prepare(
                    preferences,
                    Kind::Message,
                    background(),
                    "private name: secret text",
                    now
                )
                .is_none()
        );
        preferences.enabled = true;
        let private = notifications
            .prepare(
                preferences,
                Kind::Message,
                background(),
                "private name: secret text",
                now,
            )
            .unwrap();
        assert_eq!(private, "Новое сообщение в Campfire");
        assert!(!notifications.should_dismiss(false));
        assert!(notifications.should_dismiss(true));
        assert!(!notifications.should_dismiss(true));
        let restored: Preferences =
            serde_json::from_str(&serde_json::to_string(&preferences).unwrap()).unwrap();
        assert_eq!(restored, preferences);
        assert_eq!(
            serde_json::from_str::<Preferences>("{}").unwrap(),
            Preferences::default()
        );
        preferences.show_content = true;
        let preview = notifications
            .prepare(
                preferences,
                Kind::Call,
                background(),
                "caller\0\n: hello",
                now,
            )
            .unwrap();
        assert_eq!(preview, "caller: hello");
    }

    #[test]
    fn focus_dnd_own_messages_and_disabled_types_do_not_consume_rate_limits() {
        let mut notifications = Notifications::default();
        let now = Instant::now();
        let preferences = Preferences {
            enabled: true,
            ..Default::default()
        };
        for delivery in [
            Delivery {
                focused: true,
                ..background()
            },
            Delivery {
                do_not_disturb: true,
                ..background()
            },
            Delivery {
                own_message: true,
                ..background()
            },
        ] {
            assert!(
                notifications
                    .prepare(preferences, Kind::Message, delivery, "test", now)
                    .is_none()
            );
        }
        assert!(
            notifications
                .prepare(
                    Preferences {
                        messages: false,
                        ..preferences
                    },
                    Kind::Message,
                    background(),
                    "test",
                    now
                )
                .is_none()
        );
        assert!(
            notifications
                .prepare(preferences, Kind::Message, background(), "test", now)
                .is_some()
        );
        assert!(
            notifications
                .prepare(
                    preferences,
                    Kind::Message,
                    background(),
                    "test",
                    now + Duration::from_secs(4)
                )
                .is_none()
        );
        assert!(
            notifications
                .prepare(preferences, Kind::Call, background(), "test", now)
                .is_some()
        );
        assert!(
            notifications
                .prepare(
                    preferences,
                    Kind::Message,
                    background(),
                    "test",
                    now + Duration::from_secs(5)
                )
                .is_some()
        );
        assert!(
            notifications
                .prepare(
                    Preferences {
                        calls: false,
                        ..preferences
                    },
                    Kind::Call,
                    background(),
                    "test",
                    now + Duration::from_secs(6)
                )
                .is_none()
        );
    }
}
