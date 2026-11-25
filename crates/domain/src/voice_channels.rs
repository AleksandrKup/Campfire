//! Voice channels available in every room.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VoiceChannel {
    #[default]
    General,
    Games,
    Chill,
}

impl VoiceChannel {
    pub const ALL: [Self; 3] = [Self::General, Self::Games, Self::Chill];
}
