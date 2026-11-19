use eframe::egui::{self, Color32, Pos2, RichText, Stroke, Vec2};
pub const BACKGROUND_COLOR: Color32 = Color32::from_rgb(25, 27, 32);
pub const SIDEBAR_COLOR: Color32 = Color32::from_rgb(18, 20, 24);
pub const RAIL_COLOR: Color32 = Color32::from_rgb(13, 15, 18);
pub const SURFACE: Color32 = Color32::from_rgb(34, 37, 43);
pub const CONTROL_SURFACE: Color32 = Color32::from_rgb(43, 47, 55);
const SELECTED_SURFACE: Color32 = Color32::from_rgb(54, 47, 45);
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

pub fn primary_button(label: &str) -> egui::Button<'_> {
    egui::Button::new(egui::RichText::new(label).strong().color(RAIL_COLOR))
        .fill(ACCENT)
        .corner_radius(8)
        .min_size(egui::vec2(90.0, 34.0))
}

#[derive(Clone, Copy)]
pub enum Icon {
    Microphone,
    Sound,
    Settings,
    Share,
    Hangup,
    Plus,
    Fullscreen,
    People,
    Chat,
    Back,
    Search,
    More,
    Smile,
    Sticker,
    Send,
    Invite,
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
                SELECTED_SURFACE
            } else {
                CONTROL_SURFACE
            },
        );
    }
    if response.has_focus() {
        interface.painter().rect_stroke(
            rect,
            8,
            Stroke::new(1.0, ACCENT),
            egui::StrokeKind::Inside,
        );
    }
    let color = if selected { ACCENT } else { MUTED };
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
    let text = RichText::new(label).color(if selected { TEXT } else { color });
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

pub fn message_editor(draft: &mut String, width: f32) -> egui::TextEdit<'_> {
    egui::TextEdit::multiline(draft)
        .id(egui::Id::new(CHAT_COMPOSER_ID))
        .frame(egui::Frame::NONE)
        .desired_width(width)
        .desired_rows(1)
        .min_size(egui::vec2(width, 34.0))
        .vertical_align(egui::Align::Center)
        .margin(egui::Margin::symmetric(5, 6))
        .char_limit(crate::network::MAX_CHAT_MESSAGE_BYTES)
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
            if highlighted { ACCENT } else { CONTROL_SURFACE },
        );
    }
    if response.has_focus() {
        interface.painter().rect_stroke(
            rect,
            9,
            Stroke::new(1.0, ACCENT),
            egui::StrokeKind::Inside,
        );
    }
    let color = if highlighted {
        RAIL_COLOR
    } else if selected {
        ACCENT
    } else {
        MUTED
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
                SURFACE
            },
        );
    }
    if response.has_focus() {
        interface.painter().rect_stroke(
            rect,
            7.0,
            Stroke::new(1.0, ACCENT),
            egui::StrokeKind::Inside,
        );
    }
    paint_icon(
        interface.painter(),
        rect.center(),
        icon,
        if active { RED } else { TEXT },
    );
    response.on_hover_text(tooltip)
}
pub fn paint_icon(painter: &egui::Painter, center: Pos2, icon: Icon, color: Color32) {
    let stroke = Stroke::new(1.8, color);
    let line = |start_offset: [f32; 2], end_offset: [f32; 2]| {
        painter.line_segment(
            [
                center + Vec2::new(start_offset[0], start_offset[1]),
                center + Vec2::new(end_offset[0], end_offset[1]),
            ],
            stroke,
        );
    };
    match icon {
        Icon::Microphone => {
            painter.rect_stroke(
                egui::Rect::from_center_size(center + Vec2::new(0.0, -3.0), egui::vec2(7.0, 12.0)),
                4.0,
                stroke,
                egui::StrokeKind::Inside,
            );
            painter.add(egui::Shape::line(
                vec![
                    center + egui::vec2(-7.0, -3.0),
                    center + egui::vec2(-7.0, 1.0),
                    center + egui::vec2(-4.0, 5.0),
                    center + egui::vec2(4.0, 5.0),
                    center + egui::vec2(7.0, 1.0),
                    center + egui::vec2(7.0, -3.0),
                ],
                stroke,
            ));
            line([0.0, 5.0], [0.0, 9.0]);
            line([-4.0, 9.0], [4.0, 9.0]);
        }
        Icon::Sound => {
            painter.add(egui::Shape::line(
                vec![
                    center + egui::vec2(-5.0, 0.0),
                    center + egui::vec2(-5.0, -5.0),
                    center + egui::vec2(0.0, -8.0),
                    center + egui::vec2(5.0, -5.0),
                    center + egui::vec2(5.0, 0.0),
                ],
                stroke,
            ));
            painter.rect_filled(
                egui::Rect::from_center_size(center + egui::vec2(-6.0, 3.0), egui::vec2(4.0, 8.0)),
                2.0,
                color,
            );
            painter.rect_filled(
                egui::Rect::from_center_size(center + egui::vec2(6.0, 3.0), egui::vec2(4.0, 8.0)),
                2.0,
                color,
            );
        }
        Icon::Settings => {
            painter.circle_stroke(center, 6.0, stroke);
            painter.circle_stroke(center, 2.0, stroke);
            for segment_index in 0..8 {
                let start_offset = segment_index as f32 * std::f32::consts::TAU / 8.0;
                let direction = egui::vec2(start_offset.cos(), start_offset.sin());
                painter.line_segment(
                    [center + direction * 7.0, center + direction * 10.0],
                    stroke,
                );
            }
        }
        Icon::Share => {
            painter.rect_stroke(
                egui::Rect::from_center_size(center, egui::vec2(21.0, 14.0)),
                2.0,
                stroke,
                egui::StrokeKind::Inside,
            );
            line([0.0, 0.0], [0.0, -5.0]);
            line([-3.0, -2.0], [0.0, -5.0]);
            line([0.0, -5.0], [3.0, -2.0]);
            line([0.0, 7.0], [0.0, 10.0]);
            line([-4.0, 10.0], [4.0, 10.0]);
        }
        Icon::Hangup => {
            painter.add(egui::Shape::line(
                vec![
                    center + egui::vec2(-9.0, 4.0),
                    center + egui::vec2(-8.0, 0.0),
                    center + egui::vec2(-3.0, -3.0),
                    center + egui::vec2(3.0, -3.0),
                    center + egui::vec2(8.0, 0.0),
                    center + egui::vec2(9.0, 4.0),
                ],
                Stroke::new(4.0, color),
            ));
        }
        Icon::Plus => {
            line([-7.0, 0.0], [7.0, 0.0]);
            line([0.0, -7.0], [0.0, 7.0]);
        }
        Icon::Fullscreen => {
            for (x, y) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
                line([x * 4.0, y * 9.0], [x * 9.0, y * 9.0]);
                line([x * 9.0, y * 9.0], [x * 9.0, y * 4.0]);
            }
        }
        Icon::People => {
            painter.circle_stroke(center + egui::vec2(-3.0, -4.0), 3.0, stroke);
            painter.circle_stroke(center + egui::vec2(6.0, -2.0), 2.5, stroke);
            painter.add(egui::Shape::line(
                vec![
                    center + egui::vec2(-10.0, 7.0),
                    center + egui::vec2(-8.0, 2.0),
                    center + egui::vec2(2.0, 2.0),
                    center + egui::vec2(4.0, 7.0),
                ],
                stroke,
            ));
            line([6.0, 3.0], [10.0, 7.0]);
        }
        Icon::Chat => {
            painter.rect_stroke(
                egui::Rect::from_center_size(center, egui::vec2(18.0, 13.0)),
                3.0,
                stroke,
                egui::StrokeKind::Inside,
            );
            line([-5.0, 6.0], [-6.0, 10.0]);
            line([-6.0, 10.0], [-1.0, 6.0]);
        }
        Icon::Back => {
            line([5.0, -7.0], [-3.0, 0.0]);
            line([-3.0, 0.0], [5.0, 7.0]);
        }
        Icon::Search => {
            painter.circle_stroke(center + egui::vec2(-2.0, -2.0), 5.5, stroke);
            line([2.0, 2.0], [8.0, 8.0]);
        }
        Icon::More => {
            for offset in [-6.0, 0.0, 6.0] {
                painter.circle_filled(center + egui::vec2(offset, 0.0), 1.4, color);
            }
        }
        Icon::Smile => {
            painter.circle_stroke(center, 9.0, stroke);
            for offset in [-3.0, 3.0] {
                painter.circle_filled(center + egui::vec2(offset, -2.0), 1.1, color);
            }
            painter.add(egui::Shape::line(
                vec![
                    center + egui::vec2(-4.0, 2.0),
                    center + egui::vec2(-2.0, 4.0),
                    center + egui::vec2(2.0, 4.0),
                    center + egui::vec2(4.0, 2.0),
                ],
                stroke,
            ));
        }
        Icon::Sticker => {
            painter.add(egui::Shape::closed_line(
                vec![
                    center + egui::vec2(-8.0, -8.0),
                    center + egui::vec2(8.0, -8.0),
                    center + egui::vec2(8.0, 1.0),
                    center + egui::vec2(1.0, 8.0),
                    center + egui::vec2(-8.0, 8.0),
                ],
                stroke,
            ));
            line([1.0, 8.0], [1.0, 1.0]);
            line([1.0, 1.0], [8.0, 1.0]);
        }
        Icon::Send => {
            line([-6.0, 5.0], [6.0, -5.0]);
            line([-3.0, -5.0], [6.0, -5.0]);
            line([6.0, -5.0], [6.0, 4.0]);
        }
        Icon::Invite => {
            painter.circle_stroke(center + egui::vec2(-3.0, -4.0), 3.4, stroke);
            painter.add(egui::Shape::line(
                vec![
                    center + egui::vec2(-9.0, 7.0),
                    center + egui::vec2(-7.0, 3.0),
                    center + egui::vec2(1.0, 3.0),
                    center + egui::vec2(3.0, 7.0),
                ],
                stroke,
            ));
            line([4.0, -1.0], [11.0, -1.0]);
            line([7.5, -4.5], [7.5, 2.5]);
        }
    }
}
pub fn avatar(
    interface: &mut egui::Ui,
    name: &str,
    key: &str,
    size: f32,
    speaking: bool,
) -> egui::Response {
    let (rect, response) =
        interface.allocate_exact_size(egui::vec2(size, size), egui::Sense::hover());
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
        painter.circle_stroke(center, size / 2.0 + 3.0, Stroke::new(3.0, GREEN));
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
        TEXT,
    );
}
pub fn badge(painter: &egui::Painter, rect: egui::Rect, text: &str, color: Color32) {
    painter.rect_filled(rect, 4.0, color);
    painter.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        text,
        egui::FontId::proportional(11.0),
        Color32::WHITE,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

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
