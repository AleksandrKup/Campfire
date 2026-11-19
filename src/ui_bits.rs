use eframe::egui::{self, Color32, Pos2, Stroke, Vec2};
pub const BACKGROUND_COLOR: Color32 = Color32::from_rgb(27, 27, 31);
pub const SIDEBAR_COLOR: Color32 = Color32::from_rgb(19, 19, 22);
pub const TEXT: Color32 = Color32::from_rgb(237, 237, 241);
pub const MUTED: Color32 = Color32::from_rgb(149, 151, 161);
pub const ACCENT: Color32 = Color32::from_rgb(244, 155, 86);
pub const GREEN: Color32 = Color32::from_rgb(64, 184, 120);
pub const RED: Color32 = Color32::from_rgb(223, 66, 78);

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
    Send,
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
    if active || response.hovered() {
        interface.painter().rect_filled(
            rect,
            7.0,
            if active {
                Color32::from_rgb(73, 36, 40)
            } else {
                Color32::from_rgb(47, 48, 55)
            },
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
        Icon::Send => {
            painter.add(egui::Shape::closed_line(
                vec![
                    center + egui::vec2(-8.0, -8.0),
                    center + egui::vec2(10.0, 0.0),
                    center + egui::vec2(-8.0, 8.0),
                    center + egui::vec2(-4.0, 0.0),
                ],
                stroke,
            ));
            line([-4.0, 0.0], [8.0, 0.0]);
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
