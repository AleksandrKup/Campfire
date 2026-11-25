use eframe::egui::{self, Color32, Stroke};

mod palette;
mod preferences;
#[cfg(test)]
mod tests;
pub(crate) use campfire_application::profile::preferences::Appearance as Preferences;
pub(crate) use preferences::show as show_preferences;

pub fn background_color() -> Color32 {
    palette::current().background
}
pub fn sidebar_color() -> Color32 {
    palette::current().sidebar
}
pub fn rail_color() -> Color32 {
    palette::current().rail
}
pub fn surface_color() -> Color32 {
    palette::current().surface
}
pub fn control_surface_color() -> Color32 {
    palette::current().control_surface
}
pub fn border_color() -> Color32 {
    palette::current().border
}
pub fn text_color() -> Color32 {
    palette::current().text
}
pub fn muted_text_color() -> Color32 {
    palette::current().muted
}
pub fn accent_color() -> Color32 {
    palette::current().accent
}
pub fn success_color() -> Color32 {
    palette::current().success
}
pub fn danger_color() -> Color32 {
    palette::current().danger
}
pub fn selection_surface_color() -> Color32 {
    palette::current().selection
}

pub(crate) fn apply_preferences(context: &egui::Context, preferences: Preferences) {
    palette::set(palette::Palette::from_preferences(preferences));
    apply_colors(context);
}

pub(crate) fn bold_font_family() -> egui::FontFamily {
    egui::FontFamily::Name("Segoe UI Bold".into())
}

pub fn apply_theme(context: &egui::Context) {
    context.set_theme(egui::Theme::Dark);
    palette::set(palette::Palette::from_preferences(Preferences::default()));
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
    context.set_style_of(egui::Theme::Dark, style);
    apply_colors(context);
}

fn apply_colors(context: &egui::Context) {
    context.set_theme(egui::Theme::Dark);
    let mut style = (*context.style_of(egui::Theme::Dark)).clone();
    style.visuals.panel_fill = background_color();
    style.visuals.window_fill = surface_color();
    style.visuals.window_stroke = Stroke::NONE;
    style.visuals.window_corner_radius = egui::CornerRadius::same(14);
    style.visuals.extreme_bg_color = control_surface_color();
    style.visuals.text_edit_bg_color = Some(control_surface_color());
    style.visuals.override_text_color = Some(text_color());
    style.visuals.selection.bg_fill = selection_surface_color();
    style.visuals.selection.stroke = Stroke::new(1.0, accent_color());
    style.visuals.slider_trailing_fill = true;
    style.visuals.widgets.inactive.bg_fill = control_surface_color();
    style.visuals.widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
    style.visuals.widgets.inactive.bg_stroke = Stroke::NONE;
    style.visuals.widgets.inactive.corner_radius = egui::CornerRadius::same(8);
    style.visuals.widgets.hovered.bg_fill = palette::current().hovered;
    style.visuals.widgets.hovered.weak_bg_fill = style.visuals.widgets.hovered.bg_fill;
    style.visuals.widgets.hovered.bg_stroke = Stroke::NONE;
    style.visuals.widgets.hovered.corner_radius = egui::CornerRadius::same(8);
    style.visuals.widgets.active.bg_stroke = Stroke::new(1.0, accent_color());
    context.set_style_of(egui::Theme::Dark, style);
}
