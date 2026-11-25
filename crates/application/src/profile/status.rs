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
