use super::theme;
use eframe::egui::{self, Color32, Stroke};

pub(crate) fn frame(inner_margin: i8) -> egui::Frame {
    egui::Frame::new()
        .fill(theme::background_color())
        .stroke(Stroke::new(1.0, theme::border_color()))
        .corner_radius(16)
        .inner_margin(inner_margin)
}

pub(crate) fn modal(identifier: egui::Id) -> egui::Modal {
    egui::Modal::new(identifier)
        .backdrop_color(Color32::from_black_alpha(156))
        .frame(frame(20))
}

pub(crate) fn window(
    context: &egui::Context,
    title: impl Into<egui::WidgetText>,
) -> egui::Window<'_> {
    egui::Window::new(title)
        .frame(frame(20))
        .collapsible(false)
        .max_width((context.content_rect().width() - 88.0).max(280.0))
        .max_height((context.content_rect().height() - 120.0).max(180.0))
        .vscroll(true)
}
