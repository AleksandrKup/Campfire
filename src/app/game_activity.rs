use super::Campfire;
use crate::localization::tr;
use crate::profile_presence::{PresenceMode, ProfilePresence};
use eframe::egui;
use std::time::Instant;

fn choose_game_executable() -> Option<std::path::PathBuf> {
    let dialog = rfd::FileDialog::new().set_title(tr!(choose_a_game_to_show_as_your_activity));
    #[cfg(windows)]
    let dialog = dialog.add_filter(tr!(program), &["exe"]);
    dialog.pick_file()
}

impl Campfire {
    pub(super) fn live_profile_presence(&self) -> ProfilePresence {
        let mut profile = self.settings.profile_presence.normalized();
        profile.activity = self.game_activity.public_name(
            &self.settings.game_activity,
            profile.mode != PresenceMode::Invisible,
        );
        profile
    }
    pub(super) fn live_contact_profile(&self) -> crate::networking::contacts::Profile {
        let mut profile = self.settings.contact_profile();
        profile.presence = self.live_profile_presence().for_contacts();
        profile
    }
    pub(super) fn poll_game_activity(&mut self) {
        if self.game_activity.poll(
            &self.settings.game_activity,
            self.settings.profile_presence.mode != PresenceMode::Invisible,
        ) {
            self.contact_profile_dirty = true;
        }
    }
    pub(super) fn draw_game_activity_settings(&mut self, interface: &mut egui::Ui) {
        crate::ui::settings::section(interface, tr!(game_activity), |interface| {
            let previous = self.settings.game_activity.clone();
            let preferences = &mut self.settings.game_activity;
            interface.label(tr!(which_game_should_friends_and_room_members_see));
            if interface
                .radio(!preferences.enabled, tr!(hide_game_activity))
                .clicked()
            {
                preferences.enabled = false;
            }
            #[cfg(windows)]
            if interface
                .radio(
                    preferences.enabled && preferences.steam_auto,
                    tr!(detect_automatically_from_steam),
                )
                .clicked()
            {
                preferences.enabled = true;
                preferences.steam_auto = true;
            }
            if interface
                .radio(
                    preferences.enabled && !preferences.steam_auto,
                    tr!(selected_game_file),
                )
                .clicked()
            {
                preferences.enabled = true;
                preferences.steam_auto = false;
            }
            if preferences.enabled && !preferences.steam_auto {
                draw_manual_selection(interface, preferences, &mut self.game_activity.error);
            }
            if previous != *preferences {
                self.settings_changed_at = Some(Instant::now());
                self.contact_profile_dirty = true;
            }
            if !preferences.enabled {
                return;
            }
            if self.settings.profile_presence.mode == PresenceMode::Invisible {
                interface.small(tr!(invisible_mode_hides_your_game_activity));
            } else if let Some(name) = self.game_activity.public_name(preferences, true) {
                interface.label(tr!(now_showing, name = name));
            } else if let Some(error) = &self.game_activity.error {
                interface.label(error);
            } else if preferences.steam_auto && !cfg!(windows) {
                interface.small(tr!(steam_auto_detection_is_available_on_windows));
            } else if preferences.steam_auto {
                interface.small(tr!(waiting_for_a_game_from_your_steam_library));
            } else {
                interface.small(tr!(no_game_detected_yet));
            }
        });
    }
}

fn draw_manual_selection(
    interface: &mut egui::Ui,
    preferences: &mut crate::game_activity::Preferences,
    error: &mut Option<String>,
) {
    if let Some(path) = &preferences.executable {
        interface
            .add(egui::Label::new(path.display().to_string()).truncate())
            .on_hover_text(path.display().to_string());
    }
    if interface.button(tr!(choose_game_file)).clicked()
        && let Some(path) = choose_game_executable()
    {
        if path.to_str().is_some() {
            preferences.name = crate::game_activity::normalize_name(
                &path.file_stem().unwrap_or_default().to_string_lossy(),
            );
            preferences.executable = Some(path);
        } else {
            *error = Some(tr!(this_path_cannot_be_saved_as_text).into());
        }
    }
    interface.add(
        egui::TextEdit::singleline(&mut preferences.name)
            .char_limit(64)
            .hint_text(tr!(game_name_shown_to_friends)),
    );
    if preferences.executable.is_some() && interface.button(tr!(remove_game)).clicked() {
        *preferences = Default::default();
    }
}
