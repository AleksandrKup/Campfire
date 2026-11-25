use super::{palette::Palette, preferences::accent_color as color_for_accent, *};
use campfire_application::profile::preferences::{AccentChoice, ThemeChoice};

fn luminance(color: Color32) -> f64 {
    let linear = |channel: u8| {
        let normalized = f64::from(channel) / 255.0;
        if normalized <= 0.04045 {
            normalized / 12.92
        } else {
            ((normalized + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * linear(color.r()) + 0.7152 * linear(color.g()) + 0.0722 * linear(color.b())
}
fn contrast(first: Color32, second: Color32) -> f64 {
    let first = luminance(first);
    let second = luminance(second);
    (first.max(second) + 0.05) / (first.min(second) + 0.05)
}

#[test]
fn all_theme_and_accent_combinations_keep_body_text_and_button_labels_readable() {
    for theme in ThemeChoice::ALL {
        for accent in AccentChoice::ALL {
            let palette = Palette::from_preferences(Preferences { theme, accent });
            for background in [
                palette.background,
                palette.sidebar,
                palette.rail,
                palette.surface,
                palette.control_surface,
                palette.selection,
                palette.hovered,
            ] {
                for foreground in [palette.text, palette.muted] {
                    assert!(
                        contrast(foreground, background) >= 4.5,
                        "{theme:?}/{accent:?}: insufficient text contrast"
                    );
                }
            }
            assert!(contrast(palette.rail, palette.accent) >= 4.5);
            assert!(contrast(palette.accent, palette.surface) >= 4.5);
        }
    }
}

#[test]
fn preferences_round_trip_and_unknown_theme_values_fall_back_without_changing_other_fields() {
    let preferences = Preferences {
        theme: ThemeChoice::Slate,
        accent: AccentChoice::Blue,
    };
    assert_eq!(
        serde_json::from_slice::<Preferences>(&serde_json::to_vec(&preferences).unwrap()).unwrap(),
        preferences
    );
    assert_eq!(
        serde_json::from_str::<Preferences>(r#"{"theme":"future-theme","accent":"future-accent"}"#)
            .unwrap(),
        Preferences::default()
    );
}

#[test]
fn semantic_colors_follow_the_current_ui_palette_without_resetting_scale_or_fonts() {
    struct Restore(Palette);
    impl Drop for Restore {
        fn drop(&mut self) {
            palette::set(self.0);
        }
    }
    let _restore = Restore(palette::current());
    let context = egui::Context::default();
    apply_theme(&context);
    context.set_zoom_factor(1.25);
    let mut output = context.run_ui(egui::RawInput::default(), |_| {});
    output.textures_delta.clear();
    assert_eq!(context.zoom_factor(), 1.25);
    let body_font = context.style_of(egui::Theme::Dark).text_styles[&egui::TextStyle::Body].clone();
    apply_preferences(
        &context,
        Preferences {
            theme: ThemeChoice::Black,
            accent: AccentChoice::Purple,
        },
    );
    assert_eq!(background_color(), Color32::BLACK);
    assert_eq!(accent_color(), color_for_accent(AccentChoice::Purple));
    assert_eq!(
        context.style_of(egui::Theme::Dark).visuals.panel_fill,
        background_color()
    );
    assert_eq!(context.zoom_factor(), 1.25);
    assert_eq!(
        context.style_of(egui::Theme::Dark).text_styles[&egui::TextStyle::Body],
        body_font
    );
}
