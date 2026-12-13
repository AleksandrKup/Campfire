use crate::session::QueueUnavailable;
use std::{error::Error, fmt, sync::Arc};

pub mod avatar_settings;
pub mod backup;
pub mod fingerprints;
pub mod game_activity;
pub mod handoff;
pub mod preferences;
pub mod status;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StartupNotice {
    SettingsRecovered,
    DefaultsAfterRecovery,
    ProfileRestored,
    RestoreCancelled,
}

/// Validated, tightly packed RGBA pixels ready for display.
#[derive(Clone, PartialEq, Eq)]
pub struct Avatar {
    pub width: u32,
    pub height: u32,
    pub rgba: Arc<[u8]>,
}

impl fmt::Debug for Avatar {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Avatar")
            .field("width", &self.width)
            .field("height", &self.height)
            .finish_non_exhaustive()
    }
}

/// Preferences owned by the profile editor. The storage adapter merges these
/// fields into the current profile rather than replacing the persistent model.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Preferences {
    pub name: String,
    pub language: Language,
}

impl Preferences {
    pub fn rename(&mut self, name: String) {
        self.name = campfire_domain::profile::limit_display_name(name);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Language {
    Russian,
    English,
}

impl Language {
    pub fn code(self) -> &'static str {
        match self {
            Self::Russian => "ru",
            Self::English => "en",
        }
    }
}

pub type StoreError = Box<dyn Error + Send + Sync>;

/// Save the editor's fields using the active, exclusively locked profile.
pub trait Store {
    fn save(&self, preferences: Preferences) -> Result<(), StoreError>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SaveError {
    Persist,
    WorkspaceClosed,
}

impl fmt::Display for SaveError {
    fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
        output.write_str(match self {
            Self::Persist => "could not persist profile preferences",
            Self::WorkspaceClosed => "profile workspace stopped during save",
        })
    }
}

impl Error for SaveError {}

/// Edit preferences through the worker that owns the running profile.
pub trait Workspace {
    /// Queue one save. The next save may be queued after polling its result.
    fn save_preferences(&mut self, preferences: Preferences) -> Result<(), QueueUnavailable>;

    fn poll_preferences_save(&mut self) -> Option<Result<(), SaveError>>;

    fn save_interface_preferences(
        &mut self,
        preferences: preferences::InterfacePreferences,
    ) -> Result<(), QueueUnavailable>;

    fn poll_interface_preferences_save(&mut self) -> Option<Result<(), SaveError>>;

    /// Merge call control fields into the active profile.
    fn save_call_controls(
        &mut self,
        preferences: preferences::CallControlsPreferences,
    ) -> Result<(), QueueUnavailable>;

    fn poll_call_controls_save(&mut self) -> Option<Result<(), SaveError>>;

    fn save_status(&mut self, preferences: status::Preferences) -> Result<(), QueueUnavailable>;

    fn poll_status_save(&mut self) -> Option<Result<(), SaveError>>;
    fn save_game_activity(
        &mut self,
        preferences: game_activity::Preferences,
    ) -> Result<(), QueueUnavailable>;
    fn poll_game_activity_save(&mut self) -> Option<Result<(), SaveError>>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editing_a_name_applies_the_limit_at_a_character_boundary() {
        let mut preferences = Preferences {
            name: "Legacy".into(),
            language: Language::English,
        };
        preferences.rename("🎙".repeat(41));
        assert_eq!(preferences.name, "🎙".repeat(40));
        assert_eq!(preferences.language.code(), "en");
    }
}
