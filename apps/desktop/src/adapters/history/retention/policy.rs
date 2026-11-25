use anyhow::{Result, ensure};
use campfire_application::history::{HistoryError, RetentionSettings};
pub(crate) use campfire_domain::chat::retention::RetentionPeriod;
use serde::{Deserialize, Serialize};
use std::{
    fs::File,
    io::Read,
    path::{Path, PathBuf},
};

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct RetentionPolicy {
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

pub(crate) struct JsonRetentionSettings(pub PathBuf);

impl RetentionSettings for JsonRetentionSettings {
    fn load_period(&self) -> Result<RetentionPeriod, HistoryError> {
        RetentionPolicy::load(&self.0)
            .map(|policy| policy.period)
            .map_err(anyhow::Error::into_boxed_dyn_error)
    }

    fn save_period(&self, period: RetentionPeriod) -> Result<(), HistoryError> {
        RetentionPolicy::with_period(period)
            .save(&self.0)
            .map_err(anyhow::Error::into_boxed_dyn_error)
    }
}
