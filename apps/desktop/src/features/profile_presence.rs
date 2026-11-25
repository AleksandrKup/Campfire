use crate::localization::tr;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum PresenceMode {
    #[default]
    Online,
    Away,
    DoNotDisturb,
    #[serde(other)]
    Invisible,
}

impl PresenceMode {
    pub(crate) const ALL: [Self; 4] = [
        Self::Online,
        Self::Away,
        Self::DoNotDisturb,
        Self::Invisible,
    ];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Online => tr!(online),
            Self::Away => tr!(away),
            Self::DoNotDisturb => tr!(do_not_disturb),
            Self::Invisible => tr!(invisible),
        }
    }

    pub(crate) fn allows_ringtone(self) -> bool {
        self != Self::DoNotDisturb
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct ProfilePresence {
    pub(crate) mode: PresenceMode,
    pub(crate) status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) activity: Option<String>,
}

impl ProfilePresence {
    pub(crate) fn normalized(&self) -> Self {
        Self {
            mode: self.mode,
            activity: self
                .activity
                .as_deref()
                .map(crate::game_activity::normalize_name)
                .filter(|name| !name.is_empty()),
            status: self
                .status
                .chars()
                .filter(|character| !character.is_control())
                .take(128)
                .collect::<String>()
                .trim()
                .into(),
        }
    }

    pub(crate) fn visible_to_friends(&self, connected: bool) -> bool {
        connected && self.mode != PresenceMode::Invisible
    }

    pub(crate) fn for_contacts(&self) -> Self {
        if self.mode == PresenceMode::Invisible {
            Self {
                mode: self.mode,
                status: String::new(),
                activity: None,
            }
        } else {
            self.normalized()
        }
    }

    pub(crate) fn in_shared_room(&self) -> Self {
        if self.mode == PresenceMode::Invisible {
            Self::default()
        } else {
            self.normalized()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn invisible_does_not_publish_custom_status_in_a_shared_room_and_dnd_silences_ringing() {
        let presence = ProfilePresence {
            mode: PresenceMode::Invisible,
            status: tr!(custom_status_2).into(),
            activity: Some("Synthetic game".into()),
        };
        assert!(!presence.visible_to_friends(true));
        assert!(presence.for_contacts().status.is_empty());
        assert!(presence.for_contacts().activity.is_none());
        assert_eq!(presence.in_shared_room(), ProfilePresence::default());
        assert!(PresenceMode::Invisible.allows_ringtone());
        assert!(!PresenceMode::DoNotDisturb.allows_ringtone());
        assert!(!ProfilePresence::default().visible_to_friends(false));
    }

    #[test]
    fn status_is_bounded_by_characters_and_unknown_modes_are_hidden() {
        let presence = ProfilePresence {
            mode: PresenceMode::Away,
            status: format!("\n{}\0", "🔥".repeat(200)),
            activity: None,
        };
        assert_eq!(presence.normalized().status.chars().count(), 128);
        let restored: ProfilePresence =
            serde_json::from_str(r#"{"mode":"future-private-mode","status":"test"}"#).unwrap();
        assert_eq!(restored.mode, PresenceMode::Invisible);
        assert_eq!(
            serde_json::from_str::<ProfilePresence>("{}").unwrap(),
            ProfilePresence::default()
        );
    }
}
