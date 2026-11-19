use eframe::egui;

pub fn apply(context: &egui::Context, reduced_motion: bool) {
    for theme in [egui::Theme::Dark, egui::Theme::Light] {
        context.style_mut_of(theme, |style| {
            style.animation_time = if reduced_motion {
                0.0
            } else {
                egui::Style::default().animation_time
            };
            style.scroll_animation = if reduced_motion {
                egui::style::ScrollAnimation::none()
            } else {
                egui::style::ScrollAnimation::default()
            };
        });
    }
    context.clear_animations();
    context.request_repaint();
}
