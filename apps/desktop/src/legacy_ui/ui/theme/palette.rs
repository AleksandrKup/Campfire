use super::{Preferences, preferences::accent_color};
use campfire_application::profile::preferences::ThemeChoice;
use eframe::egui::Color32;
use std::cell::Cell;

#[derive(Clone, Copy)]
pub(super) struct Palette {
    pub background: Color32,
    pub sidebar: Color32,
    pub rail: Color32,
    pub surface: Color32,
    pub control_surface: Color32,
    pub border: Color32,
    pub text: Color32,
    pub muted: Color32,
    pub accent: Color32,
    pub success: Color32,
    pub danger: Color32,
    pub selection: Color32,
    pub hovered: Color32,
}
impl Palette {
    const fn classic() -> Self {
        Self {
            background: Color32::from_rgb(25, 27, 32),
            sidebar: Color32::from_rgb(18, 20, 24),
            rail: Color32::from_rgb(13, 15, 18),
            surface: Color32::from_rgb(34, 37, 43),
            control_surface: Color32::from_rgb(43, 47, 55),
            border: Color32::from_rgb(75, 81, 93),
            text: Color32::from_rgb(243, 245, 248),
            muted: Color32::from_rgb(181, 190, 203),
            accent: Color32::from_rgb(255, 191, 119),
            success: Color32::from_rgb(132, 199, 168),
            danger: Color32::from_rgb(255, 136, 128),
            selection: Color32::from_rgb(54, 47, 45),
            hovered: Color32::from_rgb(59, 66, 79),
        }
    }
    pub fn from_preferences(preferences: Preferences) -> Self {
        let mut palette = Self::classic();
        match preferences.theme {
            ThemeChoice::Classic => {}
            ThemeChoice::Black => {
                palette.background = Color32::BLACK;
                palette.sidebar = Color32::from_rgb(6, 6, 8);
                palette.rail = Color32::from_rgb(3, 3, 4);
                palette.surface = Color32::from_rgb(18, 18, 22);
                palette.control_surface = Color32::from_rgb(26, 26, 31);
                palette.border = Color32::from_rgb(75, 77, 86);
                palette.hovered = Color32::from_rgb(39, 39, 46);
            }
            ThemeChoice::Slate => {
                palette.background = Color32::from_rgb(34, 40, 48);
                palette.sidebar = Color32::from_rgb(26, 32, 40);
                palette.rail = Color32::from_rgb(20, 26, 34);
                palette.surface = Color32::from_rgb(44, 51, 60);
                palette.control_surface = Color32::from_rgb(55, 63, 74);
                palette.border = Color32::from_rgb(90, 100, 112);
                palette.hovered = Color32::from_rgb(64, 72, 84);
            }
        }
        palette.accent = accent_color(preferences.accent);
        if preferences != Preferences::default() {
            let blend =
                |base: u8, accent: u8| ((u16::from(base) * 7 + u16::from(accent)) / 8) as u8;
            palette.selection = Color32::from_rgb(
                blend(palette.surface.r(), palette.accent.r()),
                blend(palette.surface.g(), palette.accent.g()),
                blend(palette.surface.b(), palette.accent.b()),
            );
        }
        palette
    }
}

// One Campfire UI runs on its owning Windows event-loop thread. Deferred
// viewports use the same thread and palette; paint commands contain Color32.
thread_local! { static CURRENT: Cell<Palette> = const { Cell::new(Palette::classic()) }; }
pub(super) fn current() -> Palette {
    CURRENT.with(Cell::get)
}
pub(super) fn set(palette: Palette) {
    CURRENT.with(|current| current.set(palette));
}
