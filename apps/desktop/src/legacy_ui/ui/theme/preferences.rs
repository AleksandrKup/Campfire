use crate::localization::tr;
use campfire_application::profile::preferences::{AccentChoice, Appearance, ThemeChoice};
use eframe::egui::{self, Color32};

fn theme_label(choice: ThemeChoice) -> &'static str {
    match choice {
        ThemeChoice::Classic => tr!(classic),
        ThemeChoice::Black => tr!(black),
        ThemeChoice::Slate => tr!(slate),
    }
}

fn accent_label(choice: AccentChoice) -> &'static str {
    match choice {
        AccentChoice::Campfire => tr!(campfire),
        AccentChoice::Blue => tr!(blue),
        AccentChoice::Purple => tr!(purple),
        AccentChoice::Green => tr!(mint),
        AccentChoice::Pink => tr!(pink),
    }
}

pub(super) fn accent_color(choice: AccentChoice) -> Color32 {
    match choice {
        AccentChoice::Campfire => Color32::from_rgb(255, 191, 119),
        AccentChoice::Blue => Color32::from_rgb(143, 196, 255),
        AccentChoice::Purple => Color32::from_rgb(181, 170, 255),
        AccentChoice::Green => Color32::from_rgb(132, 199, 168),
        AccentChoice::Pink => Color32::from_rgb(255, 168, 206),
    }
}

pub(crate) fn show(appearance: &mut Appearance, interface: &mut egui::Ui) -> bool {
    let previous = *appearance;
    crate::ui::settings::section(interface, tr!(appearance), |interface| {
        interface.label(tr!(dark_theme));
        egui::ComboBox::from_id_salt("appearance_theme")
            .selected_text(theme_label(appearance.theme))
            .show_ui(interface, |interface| {
                for theme in ThemeChoice::ALL {
                    interface.selectable_value(&mut appearance.theme, theme, theme_label(theme));
                }
            });
        interface.label(tr!(accent_color));
        interface.horizontal_wrapped(|interface| {
            for accent in AccentChoice::ALL {
                interface.selectable_value(&mut appearance.accent, accent, accent_label(accent));
                let (area, _) =
                    interface.allocate_exact_size(egui::vec2(12.0, 12.0), egui::Sense::hover());
                interface
                    .painter()
                    .circle_filled(area.center(), 5.0, accent_color(accent));
            }
        });
        interface.small(tr!(colors_apply_immediately_and_are_saved_in_this_portable));
    });
    previous != *appearance
}
