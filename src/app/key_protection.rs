use super::Campfire;
#[cfg(windows)]
use crate::{
    profile_keys,
    ui::{settings, theme},
};
use eframe::egui;

#[cfg(windows)]
#[derive(Default)]
pub(super) struct KeyProtection {
    mode: Option<Result<bool, String>>,
    error: Option<(bool, String)>,
}

impl Campfire {
    #[cfg(windows)]
    pub(super) fn draw_key_protection(&mut self, interface: &mut egui::Ui) {
        settings::section(interface, "Защита ключей", |interface| {
            let mode = self.key_protection.mode.get_or_insert_with(|| {
                profile_keys::enabled(&self.paths.settings).map_err(|error| error.to_string())
            });
            let enabled = match mode {
                Ok(enabled) => *enabled,
                Err(error) => {
                    interface.colored_label(theme::danger_color(), error.as_str());
                    return;
                }
            };
            interface.label(
                "Защита привязывает ключи к учётной записи Windows. Для переноса на другой ПК используйте зашифрованную копию профиля.",
            );
            let toggle = if enabled {
                "Отключить защиту"
            } else {
                "Защитить ключи учётной записью Windows"
            };
            if interface.button(toggle).clicked() {
                self.set_key_protection(!enabled);
            }
            if let Some((requested, error)) = &self.key_protection.error {
                interface.colored_label(theme::danger_color(), error);
                let requested = *requested;
                if interface.button("Повторить").clicked() {
                    self.set_key_protection(requested);
                }
            }
        });
    }

    #[cfg(target_os = "linux")]
    pub(super) fn draw_key_protection(&mut self, interface: &mut egui::Ui) {
        crate::ui::settings::section(interface, "Защита ключей", |interface| {
            interface.label("Файлы ключей доступны только владельцу профиля. Для переноса на другой ПК используйте зашифрованную копию.");
        });
    }

    #[cfg(windows)]
    fn set_key_protection(&mut self, enabled: bool) {
        self.key_protection.error = profile_keys::set_enabled(&self.paths.settings, enabled)
            .err()
            .map(|error| (enabled, format!("{error:#}")));
        self.key_protection.mode = None;
    }
}
