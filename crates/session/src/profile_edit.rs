//! Durable profile edits used by the single owner of the running settings.
use crate::profile_settings::{Settings, persist_preferences, save_preferences};
use campfire_application::profile::{
    Preferences, game_activity,
    preferences::{CallControlsPreferences, InterfacePreferences},
    status,
};
use std::path::Path;

pub enum Edit {
    Identity(Preferences),
    Interface(InterfacePreferences),
    CallControls(CallControlsPreferences),
    Status(status::Preferences),
    GameActivity(game_activity::Preferences),
}

pub fn game_activity_preferences(settings: &Settings) -> game_activity::Preferences {
    use game_activity::Mode;
    let activity = &settings.game_activity;
    game_activity::Preferences {
        mode: match (activity.enabled, activity.steam_auto) {
            (false, _) => Mode::Hidden,
            (true, true) => Mode::Steam,
            (true, false) => Mode::SelectedGame,
        },
        executable: activity.executable.clone(),
        name: activity.name.clone(),
    }
}

pub fn interface_preferences(settings: &Settings) -> InterfacePreferences {
    InterfacePreferences {
        appearance: settings.appearance,
        scale: settings.interface_scale,
        chat_density: settings.chat_density,
        reduced_motion: settings.reduced_motion,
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
    settings.reduced_motion = preferences.reduced_motion;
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
        Edit::GameActivity(preferences) => {
            use game_activity::Mode;
            let next = campfire_infrastructure::game_activity::Preferences {
                enabled: preferences.mode != Mode::Hidden,
                steam_auto: preferences.mode == Mode::Steam
                    || (preferences.mode == Mode::Hidden && settings.game_activity.steam_auto),
                executable: preferences.executable,
                name: status::normalize_activity(&preferences.name),
            };
            let previous = std::mem::replace(&mut settings.game_activity, next);
            if let Err(error) = persist_preferences(directory, settings) {
                settings.game_activity = previous;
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
