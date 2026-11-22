use super::Campfire;
use crate::profile_presence::{PresenceMode, ProfilePresence};
use eframe::egui;
use std::time::Instant;

fn choose_game_executable() -> Option<std::path::PathBuf> {
    let dialog = rfd::FileDialog::new().set_title("Выбрать игру для показа активности");
    #[cfg(windows)]
    let dialog = dialog.add_filter("Программа", &["exe"]);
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
        crate::ui::settings::section(
            interface,
            "Игровая активность",
            |interface| {
                let previous = self.settings.game_activity.clone();
                let preferences = &mut self.settings.game_activity;
                interface.label("Какую игру показывать друзьям и участникам комнаты?");
                if interface
                    .radio(!preferences.enabled, "Не показывать")
                    .clicked()
                {
                    preferences.enabled = false;
                }
                #[cfg(windows)]
                if interface
                    .radio(
                        preferences.enabled && preferences.steam_auto,
                        "Автоматически из Steam",
                    )
                    .clicked()
                {
                    preferences.enabled = true;
                    preferences.steam_auto = true;
                }
                if interface
                    .radio(
                        preferences.enabled && !preferences.steam_auto,
                        "Выбранный файл игры",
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
                    interface.small("Игра скрыта режимом «Невидимый».");
                } else if let Some(name) = self.game_activity.public_name(preferences, true) {
                    interface.label(format!("Сейчас показывается: {name}"));
                } else if let Some(error) = &self.game_activity.error {
                    interface.label(error);
                } else if preferences.steam_auto && !cfg!(windows) {
                    interface.small("Автоопределение Steam доступно в Windows.");
                } else if preferences.steam_auto {
                    interface.small("Ожидание игры из библиотеки Steam.");
                } else {
                    interface.small("Игра не обнаружена или проверка ещё выполняется.");
                }
            },
        );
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
    if interface.button("Выбрать файл игры…").clicked()
        && let Some(path) = choose_game_executable()
    {
        if path.to_str().is_some() {
            preferences.name = crate::game_activity::normalize_name(
                &path.file_stem().unwrap_or_default().to_string_lossy(),
            );
            preferences.executable = Some(path);
        } else {
            *error = Some("Этот путь не удаётся сохранить как текст".into());
        }
    }
    interface.add(
        egui::TextEdit::singleline(&mut preferences.name)
            .char_limit(64)
            .hint_text("Имя игры, видимое друзьям"),
    );
    if preferences.executable.is_some() && interface.button("Убрать игру").clicked() {
        *preferences = Default::default();
    }
}
