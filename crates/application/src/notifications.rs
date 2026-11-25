//! Settings and delivery policy for optional desktop attention and voice sounds.

use crate::{
    profile::preferences::NotificationPreferences, room::TextChannel, session::QueueUnavailable,
};
use serde::{Deserialize, Serialize};
use std::{
    fmt,
    future::Future,
    pin::Pin,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sounds {
    pub volume_percent: u16,
    pub ringtone: bool,
    pub participant_activity: bool,
}

impl Default for Sounds {
    fn default() -> Self {
        Self {
            volume_percent: 100,
            ringtone: true,
            participant_activity: true,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Preferences {
    pub desktop: NotificationPreferences,
    pub sounds: Sounds,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Message,
    Mention,
    Call,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    Room(TextChannel),
    Direct(crate::contacts::ContactId),
    Call,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Attention {
    pub kind: Kind,
    pub origin: Origin,
    pub preview: Option<String>,
}

impl fmt::Debug for Attention {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Attention")
            .field("kind", &self.kind)
            .field("origin", &self.origin)
            .finish_non_exhaustive()
    }
}

#[derive(Default)]
pub struct Policy {
    last: [Option<Instant>; 3],
    visible: bool,
    revision: u64,
}

pub struct Delivery {
    pub revision: u64,
    pub body: Option<String>,
}

impl Policy {
    pub fn show(
        &mut self,
        preferences: NotificationPreferences,
        attention: Attention,
        suppressed: bool,
        generic: impl FnOnce(Kind) -> &'static str,
        now: Instant,
    ) -> Option<Delivery> {
        if suppressed || !preferences.enabled {
            return None;
        }
        let (index, enabled) = match attention.kind {
            Kind::Message => (0, preferences.messages && !preferences.mentions_only),
            Kind::Mention => (1, preferences.messages),
            Kind::Call => (2, preferences.calls),
        };
        if !enabled
            || self.last[index]
                .is_some_and(|last| now.saturating_duration_since(last) < Duration::from_secs(5))
        {
            return None;
        }
        let sanitized = preferences
            .show_content
            .then_some(attention.preview)
            .flatten()
            .map(|body| {
                body.chars()
                    .filter(|character| !character.is_control())
                    .take(240)
                    .collect::<String>()
            })
            .filter(|body| !body.is_empty());
        self.last[index] = Some(now);
        self.visible = true;
        Some(self.delivery(Some(
            sanitized.unwrap_or_else(|| generic(attention.kind).into()),
        )))
    }

    pub fn dismiss(&mut self) -> Option<Delivery> {
        std::mem::take(&mut self.visible).then(|| self.delivery(None))
    }

    fn delivery(&mut self, body: Option<String>) -> Delivery {
        self.revision += 1;
        Delivery {
            revision: self.revision,
            body,
        }
    }
}

/// Presentation can schedule this effect on its executor. Implementations
/// discard revisions older than the last action applied to the native service.
pub trait Publisher: Send + Sync {
    fn deliver(
        self: std::sync::Arc<Self>,
        delivery: Delivery,
    ) -> Pin<Box<dyn Future<Output = ()> + Send>>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sound {
    Participant,
    Ringtone,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Request {
    Save(Preferences),
    Preview { sound: Sound, volume_percent: u16 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    Saved(Preferences),
    SaveFailed,
    PreviewFailed,
}

pub trait Workspace {
    fn request_notifications(&mut self, request: Request) -> Result<(), QueueUnavailable>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mention_throttling_honors_opt_in_dnd_and_private_content_defaults() {
        let now = Instant::now();
        let mut state = Policy::default();
        let mut preferences = NotificationPreferences::default();
        let attention = Attention {
            kind: Kind::Mention,
            origin: Origin::Room(TextChannel::General),
            preview: Some("private message".into()),
        };
        let default_text = |_| "You were mentioned";
        assert!(
            state
                .show(preferences, attention.clone(), false, default_text, now)
                .is_none()
        );
        preferences.enabled = true;
        preferences.mentions_only = true;
        assert!(
            state
                .show(preferences, attention.clone(), true, default_text, now)
                .is_none()
        );
        let delivered = state
            .show(preferences, attention.clone(), false, default_text, now)
            .unwrap();
        assert_eq!(delivered.body.as_deref(), Some("You were mentioned"));
        assert!(
            state
                .show(preferences, attention, false, default_text, now)
                .is_none()
        );
        assert_eq!(state.dismiss().unwrap().revision, delivered.revision + 1);
        assert!(state.dismiss().is_none());
    }
}
