mod icons;

pub(crate) use icons::{Icon, paint_icon};

use super::theme::{
    accent_color, control_surface_color, danger_color, muted_text_color, rail_color, success_color,
    surface_color, text_color,
};
use eframe::egui::{self, Color32, Pos2, RichText, Stroke, Vec2};

use super::theme::selection_surface_color;

pub fn primary_button(label: &str) -> egui::Button<'_> {
    egui::Button::new(egui::RichText::new(label).strong().color(rail_color()))
        .fill(accent_color())
        .corner_radius(8)
        .min_size(egui::vec2(90.0, 34.0))
}

pub fn navigation_row(
    interface: &mut egui::Ui,
    label: &str,
    icon: Option<Icon>,
    selected: bool,
) -> egui::Response {
    let (rect, response) = interface.allocate_exact_size(
        egui::vec2(interface.available_width(), 36.0),
        egui::Sense::click(),
    );
    response.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::WidgetType::SelectableLabel,
            interface.is_enabled(),
            selected,
            label,
        )
    });
    if selected || response.hovered() {
        interface.painter().rect_filled(
            rect,
            8,
            if selected {
                selection_surface_color()
            } else {
                control_surface_color()
            },
        );
    }
    if response.has_focus() {
        interface.painter().rect_stroke(
            rect,
            8,
            Stroke::new(1.0, accent_color()),
            egui::StrokeKind::Inside,
        );
    }
    let color = if selected {
        accent_color()
    } else {
        muted_text_color()
    };
    let mut text_rect = rect.shrink2(egui::vec2(11.0, 0.0));
    if let Some(icon) = icon {
        paint_icon(
            interface.painter(),
            egui::pos2(rect.left() + 17.0, rect.center().y),
            icon,
            color,
        );
        text_rect.min.x += 24.0;
    }
    let text = RichText::new(label).color(if selected { text_color() } else { color });
    let label = egui::WidgetText::from(if selected { text.strong() } else { text }).into_galley(
        interface,
        Some(egui::TextWrapMode::Truncate),
        text_rect.width().max(0.0),
        egui::TextStyle::Body,
    );
    let origin = egui::pos2(
        text_rect.left(),
        text_rect.center().y - label.size().y * 0.5,
    );
    interface.painter().galley(origin, label, color);
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

pub const CHAT_COMPOSER_ID: &str = "chat_composer_editor";

pub fn bounded_editor(
    interface: &mut egui::Ui,
    identifier: &str,
    width: f32,
    maximum_height: f32,
    editor: egui::TextEdit<'_>,
) -> egui::scroll_area::ScrollAreaOutput<egui::text_edit::TextEditOutput> {
    egui::ScrollArea::vertical()
        .id_salt(identifier)
        .max_width(width)
        .max_height(maximum_height)
        .min_scrolled_height(0.0)
        .auto_shrink([false, true])
        .show(interface, |interface| editor.show(interface))
}

pub fn message_editor(draft: &mut String, width: f32) -> egui::TextEdit<'_> {
    egui::TextEdit::multiline(draft)
        .id(egui::Id::new(CHAT_COMPOSER_ID))
        .frame(egui::Frame::NONE)
        .desired_width(width)
        .desired_rows(1)
        .min_size(egui::vec2(width, 34.0))
        .vertical_align(egui::Align::Center)
        .margin(egui::Margin::symmetric(5, 6))
        .char_limit(crate::networking::room::MAX_CHAT_MESSAGE_BYTES)
        .hint_text("Сообщение в #общий")
        .return_key(Some(egui::KeyboardShortcut::new(
            egui::Modifiers::SHIFT,
            egui::Key::Enter,
        )))
}

pub fn toolbar_icon(
    interface: &mut egui::Ui,
    icon: Icon,
    selected: bool,
    primary: bool,
    tooltip: &str,
) -> egui::Response {
    let (rect, response) =
        interface.allocate_exact_size(egui::Vec2::splat(34.0), egui::Sense::click());
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, interface.is_enabled(), tooltip)
    });
    let highlighted = primary && interface.is_enabled();
    if highlighted || selected || response.hovered() {
        interface.painter().rect_filled(
            rect,
            9,
            if highlighted {
                accent_color()
            } else {
                control_surface_color()
            },
        );
    }
    if response.has_focus() {
        interface.painter().rect_stroke(
            rect,
            9,
            Stroke::new(1.0, accent_color()),
            egui::StrokeKind::Inside,
        );
    }
    let color = if highlighted {
        rail_color()
    } else if selected {
        accent_color()
    } else {
        muted_text_color()
    };
    paint_icon(interface.painter(), rect.center(), icon, color);
    response
        .on_hover_text(tooltip)
        .on_hover_cursor(egui::CursorIcon::PointingHand)
}
pub fn icon_button(
    interface: &mut egui::Ui,
    icon: Icon,
    active: bool,
    tooltip: &str,
) -> egui::Response {
    let (rect, response) = interface.allocate_exact_size(Vec2::splat(34.0), egui::Sense::click());
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, interface.is_enabled(), tooltip)
    });
    if active || response.hovered() {
        interface.painter().rect_filled(
            rect,
            7.0,
            if active {
                Color32::from_rgb(73, 36, 40)
            } else {
                surface_color()
            },
        );
    }
    if response.has_focus() {
        interface.painter().rect_stroke(
            rect,
            7.0,
            Stroke::new(1.0, accent_color()),
            egui::StrokeKind::Inside,
        );
    }
    paint_icon(
        interface.painter(),
        rect.center(),
        icon,
        if active { danger_color() } else { text_color() },
    );
    response.on_hover_text(tooltip)
}
pub fn avatar(
    interface: &mut egui::Ui,
    name: &str,
    key: &str,
    size: f32,
    speaking: bool,
) -> egui::Response {
    let (rect, response) = allocate_avatar(interface, size);
    avatar_at(
        interface.painter(),
        rect.center(),
        name,
        key,
        size,
        speaking,
    );
    response
}

/// Reserve the speaking ring even while silent, so adjacent rows never move or overlap.
pub(crate) fn avatar_extent(size: f32) -> f32 {
    size + 10.0
}

pub(crate) fn allocate_avatar(interface: &mut egui::Ui, size: f32) -> (egui::Rect, egui::Response) {
    let margin = 5.0;
    let (bounds, response) =
        interface.allocate_exact_size(Vec2::splat(avatar_extent(size)), egui::Sense::hover());
    (bounds.shrink(margin), response)
}
pub fn avatar_at(
    painter: &egui::Painter,
    center: Pos2,
    name: &str,
    key: &str,
    size: f32,
    speaking: bool,
) {
    let hash = key.bytes().fold(0u32, |hash_value, byte| {
        hash_value.wrapping_mul(31).wrapping_add(byte as u32)
    });
    let colors = [
        Color32::from_rgb(104, 82, 132),
        Color32::from_rgb(64, 112, 117),
        Color32::from_rgb(132, 91, 63),
        Color32::from_rgb(71, 93, 143),
        Color32::from_rgb(130, 72, 88),
    ];
    painter.circle_filled(center, size / 2.0, colors[hash as usize % colors.len()]);
    if speaking {
        painter.circle_stroke(center, size / 2.0 + 3.0, Stroke::new(3.0, success_color()));
    }
    let initial = name
        .chars()
        .next()
        .unwrap_or('?')
        .to_uppercase()
        .collect::<String>();
    painter.text(
        center,
        egui::Align2::CENTER_CENTER,
        initial,
        egui::FontId::proportional(size * 0.44),
        text_color(),
    );
}
pub fn badge(painter: &egui::Painter, rect: egui::Rect, text: &str, color: Color32) {
    if !rect.is_positive() {
        return;
    }
    let painter = painter.with_clip_rect(painter.clip_rect().intersect(rect));
    painter.rect_filled(rect, 4.0, color);
    let mut layout = egui::text::LayoutJob::simple(
        text.to_owned(),
        egui::FontId::proportional(11.0),
        Color32::WHITE,
        (rect.width() - 8.0).max(1.0),
    );
    layout.wrap.max_rows = 1;
    layout.wrap.break_anywhere = true;
    let text = painter.layout_job(layout);
    painter.galley(rect.center() - text.size() * 0.5, text, Color32::WHITE);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn multiline_editors_keep_thirty_lines_inside_their_scroll_view() {
        let context = egui::Context::default();
        let mut draft = (1..=30)
            .map(|line| format!("Строка {line}\n"))
            .collect::<String>();
        let mut output = context.run_ui(egui::RawInput::default(), |interface| {
            let editor = egui::TextEdit::multiline(&mut draft)
                .desired_width(220.0)
                .desired_rows(1);
            let scroll = bounded_editor(interface, "long_editor", 220.0, 96.0, editor);
            assert!(scroll.inner_rect.height() <= 96.1);
            assert!(scroll.content_size.y > scroll.inner_rect.height() * 3.0);
            let next = interface.button("Сохранить");
            assert!(next.rect.top() >= scroll.inner_rect.bottom());
            assert!(next.rect.bottom() < 160.0);
        });
        output.textures_delta.clear();
    }

    #[test]
    fn long_tile_names_stay_inside_their_badges() {
        let context = egui::Context::default();
        for width in [24.0, 70.0, 160.0, 250.0] {
            let rectangle =
                egui::Rect::from_min_size(egui::pos2(40.0, 50.0), egui::vec2(width, 23.0));
            let mut output = context.run_ui(egui::RawInput::default(), |interface| {
                badge(
                    interface.painter(),
                    rectangle,
                    &"ОченьДлинноеИмяУчастникаБезПробелов".repeat(4),
                    Color32::BLACK,
                );
            });
            let labels: Vec<_> = output
                .shapes
                .iter()
                .filter_map(|shape| match &shape.shape {
                    egui::epaint::Shape::Text(text) => Some((shape.clip_rect, text)),
                    _ => None,
                })
                .collect();
            assert_eq!(labels.len(), 1);
            let (clip_rectangle, text) = labels[0];
            assert!(rectangle.contains_rect(clip_rectangle));
            assert_eq!(text.galley.rows.len(), 1);
            assert!(text.galley.size().x <= width);
            output.textures_delta.clear();
        }
    }

    #[test]
    fn clicking_a_channel_name_activates_the_whole_row() {
        let context = egui::Context::default();
        let mut position = egui::Pos2::ZERO;
        let mut output = context.run_ui(egui::RawInput::default(), |interface| {
            let row = navigation_row(interface, "Голосовая", Some(Icon::Sound), false);
            position = egui::pos2(row.rect.left() + 62.0, row.rect.center().y);
        });
        output.textures_delta.clear();
        let mut activated = false;
        for pressed in [true, false] {
            let mut output = context.run_ui(
                egui::RawInput {
                    events: vec![
                        egui::Event::PointerMoved(position),
                        egui::Event::PointerButton {
                            pos: position,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ],
                    ..Default::default()
                },
                |interface| {
                    activated |=
                        navigation_row(interface, "Голосовая", Some(Icon::Sound), false).clicked();
                },
            );
            output.textures_delta.clear();
        }
        assert!(activated);
    }

    #[test]
    fn composer_centers_the_caret_and_grows_for_multiple_lines() {
        let context = egui::Context::default();
        let mut empty_height = 0.0;
        for (text, rows) in [
            ("", 1),
            ("Первая строка\nВторая строка", 2),
            ("Первая\nВторая\nТретья\nЧетвёртая", 4),
        ] {
            let mut draft = text.to_owned();
            let mut output = context.run_ui(egui::RawInput::default(), |interface| {
                let editor = message_editor(&mut draft, 310.0).show(interface);
                let text_center = editor.galley_pos.y + editor.galley.size().y * 0.5;
                let editor_center = editor.response.rect.center().y;
                assert!((text_center - editor_center).abs() <= 1.0);
                assert_eq!(editor.galley.rows.len(), rows);
                if text.is_empty() {
                    empty_height = editor.response.rect.height();
                } else if rows > 2 {
                    assert!(editor.response.rect.height() > empty_height);
                }
            });
            output.textures_delta.clear();
        }
    }
}
