//! Durable profile edits used by the single owner of the running settings.
use crate::profile_settings::{Settings, persist_preferences, save_preferences};
use campfire_application::profile::{
    Preferences,
    preferences::{CallControlsPreferences, InterfacePreferences},
    status,
};
use std::path::Path;

pub enum Edit {
    Identity(Preferences),
    Interface(InterfacePreferences),
    CallControls(CallControlsPreferences),
    Status(status::Preferences),
}

pub fn interface_preferences(settings: &Settings) -> InterfacePreferences {
    InterfacePreferences {
        appearance: settings.appearance,
        scale: settings.interface_scale,
        chat_density: settings.chat_density,
        close_to_tray: settings.close_to_tray,
    }
}

pub fn status_preferences(settings: &Settings) -> status::Preferences {
    status::Preferences {
        mode: settings.profile_presence.mode,
        text: settings.profile_presence.status.clone(),
    }
}

fn assign_interface(settings: &mut Settings, preferences: InterfacePreferences) {
    settings.appearance = preferences.appearance;
    settings.interface_scale = preferences.scale;
    settings.chat_density = preferences.chat_density;
    settings.close_to_tray = preferences.close_to_tray;
}

#[derive(Default)]
pub struct Effect {
    pub language_updated: bool,
    pub publish_profile: bool,
}

pub fn persist(directory: &Path, settings: &mut Settings, edit: Edit) -> anyhow::Result<Effect> {
    let effect = match edit {
        Edit::Identity(preferences) => {
            let renamed = save_preferences(directory, settings, preferences)?;
            Effect {
                language_updated: true,
                publish_profile: renamed,
            }
        }
        Edit::Interface(mut preferences) => {
            preferences.scale.normalize();
            let previous = interface_preferences(settings);
            assign_interface(settings, preferences);
            if let Err(error) = persist_preferences(directory, settings) {
                assign_interface(settings, previous);
                return Err(error);
            }
            Effect::default()
        }
        Edit::CallControls(preferences) => {
            let previous_overlay =
                std::mem::replace(&mut settings.game_overlay, preferences.overlay.normalized());
            let previous_shortcuts =
                std::mem::replace(&mut settings.global_shortcuts, preferences.shortcuts);
            let previous_chat =
                std::mem::replace(&mut settings.show_call_chat, preferences.show_call_chat);
            if let Err(error) = persist_preferences(directory, settings) {
                settings.game_overlay = previous_overlay;
                settings.global_shortcuts = previous_shortcuts;
                settings.show_call_chat = previous_chat;
                return Err(error);
            }
            Effect::default()
        }
        Edit::Status(preferences) => {
            let old_mode = std::mem::replace(&mut settings.profile_presence.mode, preferences.mode);
            let text = status::normalize_text(&preferences.text);
            let old_text = std::mem::replace(&mut settings.profile_presence.status, text);
            if let Err(error) = persist_preferences(directory, settings) {
                settings.profile_presence.mode = old_mode;
                settings.profile_presence.status = old_text;
                return Err(error);
            }
            Effect {
                publish_profile: true,
                ..Effect::default()
            }
        }
    };
    Ok(effect)
}
