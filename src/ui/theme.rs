use eframe::egui::{self, Color32, Stroke};

pub const BACKGROUND_COLOR: Color32 = Color32::from_rgb(25, 27, 32);
pub const SIDEBAR_COLOR: Color32 = Color32::from_rgb(18, 20, 24);
pub const RAIL_COLOR: Color32 = Color32::from_rgb(13, 15, 18);
pub const SURFACE: Color32 = Color32::from_rgb(34, 37, 43);
pub const CONTROL_SURFACE: Color32 = Color32::from_rgb(43, 47, 55);
pub const BORDER: Color32 = Color32::from_rgb(75, 81, 93);
pub const TEXT: Color32 = Color32::from_rgb(243, 245, 248);
pub const MUTED: Color32 = Color32::from_rgb(181, 190, 203);
pub const ACCENT: Color32 = Color32::from_rgb(255, 191, 119);
pub const GREEN: Color32 = Color32::from_rgb(132, 199, 168);
pub const RED: Color32 = Color32::from_rgb(255, 136, 128);

pub(crate) fn bold_font_family() -> egui::FontFamily {
    egui::FontFamily::Name("Segoe UI Bold".into())
}

pub fn apply_theme(context: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let system_fonts = std::env::var_os("SystemRoot")
        .map(|directory| std::path::PathBuf::from(directory).join("Fonts"));
    if let Some(directory) = &system_fonts
        && let Ok(font) = std::fs::read(directory.join("segoeui.ttf"))
    {
        let name = "Windows UI".to_owned();
        fonts
            .font_data
            .insert(name.clone(), egui::FontData::from_owned(font).into());
        fonts
            .families
            .entry(egui::FontFamily::Proportional)
            .or_default()
            .insert(0, name);
    }
    let mut bold_fonts = fonts.families[&egui::FontFamily::Proportional].clone();
    if let Some(directory) = &system_fonts
        && let Ok(font) = std::fs::read(directory.join("segoeuib.ttf"))
    {
        let name = "Windows UI Bold".to_owned();
        fonts
            .font_data
            .insert(name.clone(), egui::FontData::from_owned(font).into());
        bold_fonts.insert(0, name);
    }
    fonts.families.insert(bold_font_family(), bold_fonts);
    context.set_fonts(fonts);
    context.set_visuals(egui::Visuals::dark());
    let mut style = (*context.style_of(egui::Theme::Dark)).clone();
    style.spacing.item_spacing = egui::vec2(8.0, 7.0);
    style.spacing.button_padding = egui::vec2(9.0, 5.0);
    style
        .text_styles
        .insert(egui::TextStyle::Body, egui::FontId::proportional(15.0));
    style
        .text_styles
        .insert(egui::TextStyle::Heading, egui::FontId::proportional(24.0));
    style.visuals.panel_fill = BACKGROUND_COLOR;
    style.visuals.window_fill = SURFACE;
    style.visuals.window_stroke = Stroke::NONE;
    style.visuals.window_corner_radius = egui::CornerRadius::same(14);
    style.visuals.extreme_bg_color = CONTROL_SURFACE;
    style.visuals.text_edit_bg_color = Some(CONTROL_SURFACE);
    style.visuals.override_text_color = Some(TEXT);
    style.visuals.selection.bg_fill = Color32::from_rgb(94, 63, 41);
    style.visuals.selection.stroke = Stroke::new(1.0, ACCENT);
    style.visuals.slider_trailing_fill = true;
    style.visuals.widgets.inactive.bg_fill = CONTROL_SURFACE;
    style.visuals.widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
    style.visuals.widgets.inactive.bg_stroke = Stroke::NONE;
    style.visuals.widgets.inactive.corner_radius = egui::CornerRadius::same(8);
    style.visuals.widgets.hovered.bg_fill = Color32::from_rgb(59, 66, 79);
    style.visuals.widgets.hovered.weak_bg_fill = style.visuals.widgets.hovered.bg_fill;
    style.visuals.widgets.hovered.bg_stroke = Stroke::NONE;
    style.visuals.widgets.hovered.corner_radius = egui::CornerRadius::same(8);
    style.visuals.widgets.active.bg_stroke = Stroke::new(1.0, ACCENT);
    context.set_style_of(egui::Theme::Dark, style);
}
