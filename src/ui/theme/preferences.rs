use crate::localization::tr;
use eframe::egui::{self, Color32};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ThemeChoice {
    Black,
    Slate,
    #[default]
    #[serde(other)]
    Classic,
}
impl ThemeChoice {
    pub const ALL: [Self; 3] = [Self::Classic, Self::Black, Self::Slate];
    pub fn label(self) -> &'static str {
        match self {
            Self::Classic => tr!(classic),
            Self::Black => tr!(black),
            Self::Slate => tr!(slate),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum AccentChoice {
    Blue,
    Purple,
    Green,
    Pink,
    #[default]
    #[serde(other)]
    Campfire,
}
impl AccentChoice {
    pub const ALL: [Self; 5] = [
        Self::Campfire,
        Self::Blue,
        Self::Purple,
        Self::Green,
        Self::Pink,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Self::Campfire => tr!(campfire),
            Self::Blue => tr!(blue),
            Self::Purple => tr!(purple),
            Self::Green => tr!(mint),
            Self::Pink => tr!(pink),
        }
    }
    pub fn color(self) -> Color32 {
        match self {
            Self::Campfire => Color32::from_rgb(255, 191, 119),
            Self::Blue => Color32::from_rgb(143, 196, 255),
            Self::Purple => Color32::from_rgb(181, 170, 255),
            Self::Green => Color32::from_rgb(132, 199, 168),
            Self::Pink => Color32::from_rgb(255, 168, 206),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Preferences {
    pub theme: ThemeChoice,
    pub accent: AccentChoice,
}
impl Preferences {
    pub fn show(&mut self, interface: &mut egui::Ui) -> bool {
        let previous = *self;
        crate::ui::settings::section(interface, tr!(appearance), |interface| {
            interface.label(tr!(dark_theme));
            egui::ComboBox::from_id_salt("appearance_theme")
                .selected_text(self.theme.label())
                .show_ui(interface, |interface| {
                    for theme in ThemeChoice::ALL {
                        interface.selectable_value(&mut self.theme, theme, theme.label());
                    }
                });
            interface.label(tr!(accent_color));
            interface.horizontal_wrapped(|interface| {
                for accent in AccentChoice::ALL {
                    interface.selectable_value(&mut self.accent, accent, accent.label());
                    let (area, _) =
                        interface.allocate_exact_size(egui::vec2(12.0, 12.0), egui::Sense::hover());
                    interface
                        .painter()
                        .circle_filled(area.center(), 5.0, accent.color());
                }
            });
            interface.small(tr!(colors_apply_immediately_and_are_saved_in_this_portable));
        });
        previous != *self
    }
}
