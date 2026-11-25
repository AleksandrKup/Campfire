use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RetentionPeriod {
    SevenDays,
    ThirtyDays,
    NinetyDays,
    OneYear,
    #[default]
    #[serde(other)]
    Forever,
}
impl RetentionPeriod {
    pub const ALL: [Self; 5] = [
        Self::Forever,
        Self::SevenDays,
        Self::ThirtyDays,
        Self::NinetyDays,
        Self::OneYear,
    ];
    pub fn cutoff(self, now: u64) -> Option<u64> {
        let days = match self {
            Self::Forever => return None,
            Self::SevenDays => 7,
            Self::ThirtyDays => 30,
            Self::NinetyDays => 90,
            Self::OneYear => 365,
        };
        Some(now.saturating_sub(days * 86_400))
    }
}
