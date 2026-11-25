use crate::localization::tr;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum VoiceChannel {
    #[default]
    General,
    Games,
    Chill,
}

impl VoiceChannel {
    pub(crate) const ALL: [Self; 3] = [Self::General, Self::Games, Self::Chill];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::General => tr!(general),
            Self::Games => tr!(games),
            Self::Chill => tr!(chill),
        }
    }

    pub(crate) fn tag(self) -> u8 {
        match self {
            Self::General => 0,
            Self::Games => 1,
            Self::Chill => 2,
        }
    }

    pub(crate) fn from_tag(tag: u8) -> Option<Self> {
        match tag {
            0 => Some(Self::General),
            1 => Some(Self::Games),
            2 => Some(Self::Chill),
            _ => None,
        }
    }
}
