use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextChannel {
    #[default]
    General,
    Games,
    Media,
}

impl TextChannel {
    pub const ALL: [Self; 3] = [Self::General, Self::Games, Self::Media];

    pub fn is_general(&self) -> bool {
        *self == Self::General
    }

    /// Preserve old general-channel draft/read-marker keys without migration loss.
    pub fn scope(self, room_id: &str) -> String {
        match self {
            Self::General => room_id.to_owned(),
            Self::Games => format!("{room_id}/games"),
            Self::Media => format!("{room_id}/media"),
        }
    }
}
