use serde::{Deserialize, Serialize};

/// The reaction vocabulary shared by room messages and the local journal.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReactionEmoji {
    ThumbsUp,
    Heart,
    Laugh,
    Surprise,
    Sad,
    Fire,
}

impl ReactionEmoji {
    pub const ALL: [Self; 6] = [
        Self::ThumbsUp,
        Self::Heart,
        Self::Laugh,
        Self::Surprise,
        Self::Sad,
        Self::Fire,
    ];

    pub const fn symbol(self) -> &'static str {
        match self {
            Self::ThumbsUp => "👍",
            Self::Heart => "❤",
            Self::Laugh => "😄",
            Self::Surprise => "😮",
            Self::Sad => "😢",
            Self::Fire => "🔥",
        }
    }
}
