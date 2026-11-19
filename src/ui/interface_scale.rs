use eframe::egui::{self, gui_zoom::kb_shortcuts};
use serde::{Deserialize, Serialize};

const MIN_PERCENT: u16 = 80;
const MAX_PERCENT: u16 = 125;
const SCALE_PRESETS: [u16; 6] = [MIN_PERCENT, 90, 100, 110, 120, MAX_PERCENT];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub(crate) struct InterfaceScale(u16);

impl Default for InterfaceScale {
    fn default() -> Self {
        Self(100)
    }
}

impl InterfaceScale {
    pub(crate) fn initialize(&mut self, context: &egui::Context) {
        self.0 = self.0.clamp(MIN_PERCENT, MAX_PERCENT);
        context.options_mut(|options| options.zoom_with_keyboard = false);
        self.apply(context);
    }

    pub(crate) fn apply(self, context: &egui::Context) {
        context.set_zoom_factor(f32::from(self.0) / 100.0);
    }

    pub(crate) fn picker(self, interface: &mut egui::Ui, width: f32) -> Self {
        let mut selected = self;
        egui::ComboBox::from_id_salt("interface_scale")
            .width(width)
            .selected_text(format!("{}%", self.0))
            .show_ui(interface, |interface| {
                for percent in SCALE_PRESETS {
                    interface.selectable_value(&mut selected, Self(percent), format!("{percent}%"));
                }
            });
        selected
    }

    pub(crate) fn keyboard_scale(self, context: &egui::Context) -> Self {
        context.input_mut(|input| {
            if input.consume_shortcut(&kb_shortcuts::ZOOM_RESET) {
                return Self::default();
            }
            let increase = input.consume_shortcut(&kb_shortcuts::ZOOM_IN)
                || input.consume_shortcut(&kb_shortcuts::ZOOM_IN_SECONDARY);
            let decrease = input.consume_shortcut(&kb_shortcuts::ZOOM_OUT);
            match (increase, decrease) {
                (true, false) => SCALE_PRESETS
                    .into_iter()
                    .find(|&percent| percent > self.0)
                    .map_or(self, Self),
                (false, true) => SCALE_PRESETS
                    .into_iter()
                    .rev()
                    .find(|&percent| percent < self.0)
                    .map_or(self, Self),
                _ => self,
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restored_scale_multiplies_each_monitors_native_dpi() {
        let context = egui::Context::default();
        let mut scale: InterfaceScale = serde_json::from_str("125").unwrap();
        scale.initialize(&context);
        for (native_dpi, effective_dpi) in [(1.0, 1.25), (1.5, 1.875), (2.0, 2.5)] {
            let mut input = egui::RawInput::default();
            input
                .viewports
                .get_mut(&egui::ViewportId::ROOT)
                .unwrap()
                .native_pixels_per_point = Some(native_dpi);
            let mut output = context.run_ui(input, |interface| {
                assert_eq!(interface.ctx().pixels_per_point(), effective_dpi);
            });
            output.textures_delta.clear();
        }
        assert_eq!(serde_json::to_string(&scale).unwrap(), "125");
    }
}
