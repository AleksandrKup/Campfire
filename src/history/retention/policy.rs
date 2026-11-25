use crate::localization::tr;
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::{fs::File, io::Read, path::Path};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum RetentionPeriod {
    SevenDays,
    ThirtyDays,
    NinetyDays,
    OneYear,
    #[default]
    #[serde(other)]
    Forever,
}
impl RetentionPeriod {
    pub(crate) const ALL: [Self; 5] = [
        Self::Forever,
        Self::SevenDays,
        Self::ThirtyDays,
        Self::NinetyDays,
        Self::OneYear,
    ];
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Forever => tr!(keep_forever),
            Self::SevenDays => tr!(message_7_days),
            Self::ThirtyDays => tr!(message_30_days),
            Self::NinetyDays => tr!(message_90_days),
            Self::OneYear => tr!(message_1_year),
        }
    }
    pub(crate) fn cutoff(self, now: u64) -> Option<u64> {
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

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct RetentionPolicy {
    schema_version: u32,
    pub(crate) period: RetentionPeriod,
}
impl Default for RetentionPolicy {
    fn default() -> Self {
        Self {
            schema_version: 1,
            period: RetentionPeriod::Forever,
        }
    }
}
impl RetentionPolicy {
    pub(crate) fn with_period(period: RetentionPeriod) -> Self {
        Self {
            period,
            ..Self::default()
        }
    }

    pub(crate) fn load(settings: &Path) -> Result<Self> {
        let path = settings.join("history-retention.json");
        crate::history::ensure_regular_or_missing(&path)?;
        let file = match File::open(path) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Self::default());
            }
            Err(error) => return Err(error.into()),
        };
        let mut bytes = vec![];
        file.take(16 * 1024 + 1).read_to_end(&mut bytes)?;
        ensure!(
            bytes.len() <= 16 * 1024,
            "Слишком большой файл политики истории"
        );
        let policy: Self = serde_json::from_slice(&bytes)?;
        ensure!(
            policy.schema_version == 1,
            "Политика истории создана другой версией Campfire; автоудаление отключено"
        );
        Ok(policy)
    }

    pub(crate) fn save(&self, settings: &Path) -> Result<()> {
        crate::storage::write_atomically(
            &settings.join("history-retention.json"),
            &serde_json::to_vec_pretty(self)?,
        )
    }
}
