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
