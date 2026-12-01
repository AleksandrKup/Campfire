//! Status the profile owner shares with contacts and room participants.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    #[default]
    Online,
    Away,
    DoNotDisturb,
    #[serde(other)]
    Invisible,
}

impl Mode {
    pub const ALL: [Self; 4] = [
        Self::Online,
        Self::Away,
        Self::DoNotDisturb,
        Self::Invisible,
    ];

    pub fn allows_ringtone(self) -> bool {
        self != Self::DoNotDisturb
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Preferences {
    pub mode: Mode,
    pub text: String,
}

pub fn normalize_text(text: &str) -> String {
    text.chars()
        .filter(|character| !character.is_control())
        .take(128)
        .collect::<String>()
        .trim()
        .to_owned()
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProfilePresence {
    pub mode: Mode,
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub activity: Option<String>,
}

impl ProfilePresence {
    pub fn normalized(&self) -> Self {
        Self {
            mode: self.mode,
            activity: self
                .activity
                .as_deref()
                .map(normalize_activity)
                .filter(|name| !name.is_empty()),
            status: normalize_text(&self.status),
        }
    }

    pub fn visible_to_friends(&self, connected: bool) -> bool {
        connected && self.mode != Mode::Invisible
    }

    pub fn for_contacts(&self) -> Self {
        if self.mode == Mode::Invisible {
            Self {
                mode: self.mode,
                status: String::new(),
                activity: None,
            }
        } else {
            self.normalized()
        }
    }

    pub fn in_shared_room(&self) -> Self {
        if self.mode == Mode::Invisible {
            Self::default()
        } else {
            self.normalized()
        }
    }
}

pub fn normalize_activity(name: &str) -> String {
    name.chars()
        .filter(|character| !character.is_control())
        .take(64)
        .collect::<String>()
        .trim()
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn invisible_does_not_publish_custom_status_in_a_shared_room_and_dnd_silences_ringing() {
        let presence = ProfilePresence {
            mode: Mode::Invisible,
            status: "Private status".into(),
            activity: Some("Synthetic game".into()),
        };
        assert!(!presence.visible_to_friends(true));
        assert!(presence.for_contacts().status.is_empty());
        assert!(presence.for_contacts().activity.is_none());
        assert_eq!(presence.in_shared_room(), ProfilePresence::default());
        assert!(Mode::Invisible.allows_ringtone());
        assert!(!Mode::DoNotDisturb.allows_ringtone());
        assert!(!ProfilePresence::default().visible_to_friends(false));
    }

    #[test]
    fn status_is_bounded_by_characters_and_unknown_modes_are_hidden() {
        let presence = ProfilePresence {
            mode: Mode::Away,
            status: format!("\n{}\0", "🔥".repeat(200)),
            activity: None,
        };
        assert_eq!(presence.normalized().status.chars().count(), 128);
        let restored: ProfilePresence =
            serde_json::from_str(r#"{"mode":"future-private-mode","status":"test"}"#).unwrap();
        assert_eq!(restored.mode, Mode::Invisible);
        assert_eq!(
            serde_json::from_str::<ProfilePresence>("{}").unwrap(),
            ProfilePresence::default()
        );
    }
}
