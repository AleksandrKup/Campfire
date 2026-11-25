use super::Campfire;
use crate::localization::tr;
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
        settings::section(interface, tr!(key_protection), |interface| {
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
            interface.label(tr!(key_protection_ties_your_keys_to_your_windows_account));
            let toggle = if enabled {
                tr!(disable_protection)
            } else {
                tr!(protect_keys_with_your_windows_account)
            };
            if interface.button(toggle).clicked() {
                self.set_key_protection(!enabled);
            }
            if let Some((requested, error)) = &self.key_protection.error {
                interface.colored_label(theme::danger_color(), error);
                let requested = *requested;
                if interface.button(tr!(retry)).clicked() {
                    self.set_key_protection(requested);
                }
            }
        });
    }

    #[cfg(target_os = "linux")]
    pub(super) fn draw_key_protection(&mut self, interface: &mut egui::Ui) {
        crate::ui::settings::section(interface, tr!(key_protection), |interface| {
            interface.label(tr!(only_the_profile_owner_can_access_the_key_files));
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
