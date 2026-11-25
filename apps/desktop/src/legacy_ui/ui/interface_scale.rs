pub(crate) use campfire_application::profile::preferences::InterfaceScale;
use eframe::egui;

pub(crate) fn initialize(scale: &mut InterfaceScale, context: &egui::Context) {
    scale.normalize();
    context.options_mut(|options| options.zoom_with_keyboard = false);
    apply(*scale, context);
}

pub(crate) fn apply(scale: InterfaceScale, context: &egui::Context) {
    context.set_zoom_factor(f32::from(scale.percent()) / 100.0);
}

pub(crate) fn picker(
    scale: InterfaceScale,
    interface: &mut egui::Ui,
    width: f32,
) -> InterfaceScale {
    let mut selected = scale;
    egui::ComboBox::from_id_salt("interface_scale")
        .width(width)
        .selected_text(format!("{}%", scale.percent()))
        .show_ui(interface, |interface| {
            for preset in InterfaceScale::PRESETS {
                interface.selectable_value(&mut selected, preset, format!("{}%", preset.percent()));
            }
        });
    selected
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restored_scale_multiplies_each_monitors_native_dpi() {
        let context = egui::Context::default();
        let mut scale: InterfaceScale = serde_json::from_str("125").unwrap();
        initialize(&mut scale, &context);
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
