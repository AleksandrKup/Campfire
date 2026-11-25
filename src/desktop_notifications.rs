use crate::localization::tr;
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Preferences {
    pub enabled: bool,
    pub messages: bool,
    pub mentions_only: bool,
    pub calls: bool,
    pub show_content: bool,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            enabled: false,
            messages: true,
            mentions_only: false,
            calls: true,
            show_content: false,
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
        Some(if preferences.show_content {
            preview
                .chars()
                .filter(|character| !character.is_control())
                .take(240)
                .collect()
        } else {
            generic.into()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
