use super::{
    controls::{self, Icon},
    theme,
};
use crate::localization::tr;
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
        .max_height((context.content_rect().height() - 48.0).max(180.0))
        .vscroll(true)
}

pub(crate) fn title_with_close(
    interface: &mut egui::Ui,
    width: f32,
    title: &str,
) -> egui::Response {
    interface
        .allocate_ui_with_layout(
            egui::vec2(width, 34.0),
            egui::Layout::right_to_left(egui::Align::Center),
            |interface| {
                let close = controls::icon_button(interface, Icon::Close, false, tr!(close));
                interface.with_layout(
                    egui::Layout::left_to_right(egui::Align::Center),
                    |interface| {
                        interface
                            .add(egui::Label::new(egui::RichText::new(title).strong()).truncate());
                    },
                );
                close
            },
        )
        .inner
}

#[cfg(test)]
#[test]
fn close_icon_sits_on_the_right_and_accepts_clicks() {
    let filename = "Очень длинное имя изображения ".repeat(20);
    for (width, title) in [
        (260.0, filename.as_str()),
        (780.0, "YouTube"),
        (1120.0, filename.as_str()),
    ] {
        let context = egui::Context::default();
        let render = |events| {
            let mut control = None;
            let mut output = context.run_ui(
                egui::RawInput {
                    events,
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1240.0, 600.0),
                    )),
                    ..Default::default()
                },
                |interface| {
                    let expected_right = interface.cursor().left() + width;
                    let button = title_with_close(interface, width, title);
                    assert!((button.rect.right() - expected_right).abs() < 1.0);
                    control = Some((button.rect.center(), button.clicked()));
                },
            );
            output.textures_delta.clear();
            control.unwrap()
        };
        let (center, clicked) = render(Vec::new());
        assert!(!clicked);
        let click = |pressed| {
            vec![
                egui::Event::PointerMoved(center),
                egui::Event::PointerButton {
                    pos: center,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ]
        };
        assert!(!render(click(true)).1);
        assert!(render(click(false)).1);
    }
}
