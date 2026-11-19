use eframe::egui::{self, Color32, Pos2, Stroke, Vec2};
pub const BACKGROUND_COLOR: Color32 = Color32::from_rgb(25, 27, 32);
pub const SIDEBAR_COLOR: Color32 = Color32::from_rgb(18, 20, 24);
pub const RAIL_COLOR: Color32 = Color32::from_rgb(13, 15, 18);
pub const SURFACE: Color32 = Color32::from_rgb(34, 37, 43);
pub const BORDER: Color32 = Color32::from_rgb(75, 81, 93);
pub const TEXT: Color32 = Color32::from_rgb(243, 245, 248);
pub const MUTED: Color32 = Color32::from_rgb(181, 190, 203);
pub const ACCENT: Color32 = Color32::from_rgb(255, 191, 119);
pub const GREEN: Color32 = Color32::from_rgb(132, 199, 168);
pub const RED: Color32 = Color32::from_rgb(255, 136, 128);

pub fn apply_theme(context: &egui::Context) {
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
    style.visuals.window_stroke = Stroke::new(1.0, BORDER);
    style.visuals.override_text_color = Some(TEXT);
    style.visuals.selection.bg_fill = Color32::from_rgb(94, 63, 41);
    style.visuals.selection.stroke = Stroke::new(1.0, ACCENT);
    style.visuals.slider_trailing_fill = true;
    style.visuals.widgets.inactive.bg_fill = Color32::from_rgb(47, 52, 62);
    style.visuals.widgets.inactive.weak_bg_fill = style.visuals.widgets.inactive.bg_fill;
    style.visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, BORDER);
    style.visuals.widgets.hovered.bg_fill = Color32::from_rgb(59, 66, 79);
    style.visuals.widgets.hovered.weak_bg_fill = style.visuals.widgets.hovered.bg_fill;
    style.visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, BORDER);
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
