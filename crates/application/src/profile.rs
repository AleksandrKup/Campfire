use std::error::Error;

pub mod preferences;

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
