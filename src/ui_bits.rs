use eframe::egui::{self, Color32, Pos2, Stroke, Vec2};
pub const BG: Color32 = Color32::from_rgb(27, 27, 31);
pub const SIDE: Color32 = Color32::from_rgb(19, 19, 22);
pub const TEXT: Color32 = Color32::from_rgb(237, 237, 241);
pub const MUTED: Color32 = Color32::from_rgb(149, 151, 161);
pub const ACCENT: Color32 = Color32::from_rgb(244, 155, 86);
pub const GREEN: Color32 = Color32::from_rgb(64, 184, 120);
pub const RED: Color32 = Color32::from_rgb(223, 66, 78);

#[derive(Clone, Copy)]
pub enum Icon {
    Mic,
    Sound,
    Settings,
    Share,
    Hangup,
    Plus,
    Full,
    People,
    Send,
    Chat,
    Back,
}
pub fn icon_button(ui: &mut egui::Ui, icon: Icon, active: bool, tooltip: &str) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(34.0), egui::Sense::click());
    if active || response.hovered() {
        ui.painter().rect_filled(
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
        ui.painter(),
        rect.center(),
        icon,
        if active { RED } else { TEXT },
    );
    response.on_hover_text(tooltip)
}
pub fn paint_icon(p: &egui::Painter, c: Pos2, icon: Icon, color: Color32) {
    let stroke = Stroke::new(1.8, color);
    let line = |a: [f32; 2], b: [f32; 2]| {
        p.line_segment(
            [c + Vec2::new(a[0], a[1]), c + Vec2::new(b[0], b[1])],
            stroke,
        );
    };
    match icon {
        Icon::Mic => {
            p.rect_stroke(
                egui::Rect::from_center_size(c + Vec2::new(0.0, -3.0), egui::vec2(7.0, 12.0)),
                4.0,
                stroke,
                egui::StrokeKind::Inside,
            );
            p.add(egui::Shape::line(
                vec![
                    c + egui::vec2(-7.0, -3.0),
                    c + egui::vec2(-7.0, 1.0),
                    c + egui::vec2(-4.0, 5.0),
                    c + egui::vec2(4.0, 5.0),
                    c + egui::vec2(7.0, 1.0),
                    c + egui::vec2(7.0, -3.0),
                ],
                stroke,
            ));
            line([0.0, 5.0], [0.0, 9.0]);
            line([-4.0, 9.0], [4.0, 9.0]);
        }
        Icon::Sound => {
            p.add(egui::Shape::line(
                vec![
                    c + egui::vec2(-5.0, 0.0),
                    c + egui::vec2(-5.0, -5.0),
                    c + egui::vec2(0.0, -8.0),
                    c + egui::vec2(5.0, -5.0),
                    c + egui::vec2(5.0, 0.0),
                ],
                stroke,
            ));
            p.rect_filled(
                egui::Rect::from_center_size(c + egui::vec2(-6.0, 3.0), egui::vec2(4.0, 8.0)),
                2.0,
                color,
            );
            p.rect_filled(
                egui::Rect::from_center_size(c + egui::vec2(6.0, 3.0), egui::vec2(4.0, 8.0)),
                2.0,
                color,
            );
        }
        Icon::Settings => {
            p.circle_stroke(c, 6.0, stroke);
            p.circle_stroke(c, 2.0, stroke);
            for i in 0..8 {
                let a = i as f32 * std::f32::consts::TAU / 8.0;
                let v = egui::vec2(a.cos(), a.sin());
                p.line_segment([c + v * 7.0, c + v * 10.0], stroke);
            }
        }
        Icon::Share => {
            p.rect_stroke(
                egui::Rect::from_center_size(c, egui::vec2(21.0, 14.0)),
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
            p.add(egui::Shape::line(
                vec![
                    c + egui::vec2(-9.0, 4.0),
                    c + egui::vec2(-8.0, 0.0),
                    c + egui::vec2(-3.0, -3.0),
                    c + egui::vec2(3.0, -3.0),
                    c + egui::vec2(8.0, 0.0),
                    c + egui::vec2(9.0, 4.0),
                ],
                Stroke::new(4.0, color),
            ));
        }
        Icon::Plus => {
            line([-7.0, 0.0], [7.0, 0.0]);
            line([0.0, -7.0], [0.0, 7.0]);
        }
        Icon::Full => {
            for (x, y) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
                line([x * 4.0, y * 9.0], [x * 9.0, y * 9.0]);
                line([x * 9.0, y * 9.0], [x * 9.0, y * 4.0]);
            }
        }
        Icon::People => {
            p.circle_stroke(c + egui::vec2(-3.0, -4.0), 3.0, stroke);
            p.circle_stroke(c + egui::vec2(6.0, -2.0), 2.5, stroke);
            p.add(egui::Shape::line(
                vec![
                    c + egui::vec2(-10.0, 7.0),
                    c + egui::vec2(-8.0, 2.0),
                    c + egui::vec2(2.0, 2.0),
                    c + egui::vec2(4.0, 7.0),
                ],
                stroke,
            ));
            line([6.0, 3.0], [10.0, 7.0]);
        }
        Icon::Send => {
            p.add(egui::Shape::closed_line(
                vec![
                    c + egui::vec2(-8.0, -8.0),
                    c + egui::vec2(10.0, 0.0),
                    c + egui::vec2(-8.0, 8.0),
                    c + egui::vec2(-4.0, 0.0),
                ],
                stroke,
            ));
            line([-4.0, 0.0], [8.0, 0.0]);
        }
        Icon::Chat => {
            p.rect_stroke(
                egui::Rect::from_center_size(c, egui::vec2(18.0, 13.0)),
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
    ui: &mut egui::Ui,
    name: &str,
    key: &str,
    size: f32,
    speaking: bool,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::hover());
    avatar_at(ui.painter(), rect.center(), name, key, size, speaking);
    response
}
pub fn avatar_at(
    p: &egui::Painter,
    center: Pos2,
    name: &str,
    key: &str,
    size: f32,
    speaking: bool,
) {
    let hash = key
        .bytes()
        .fold(0u32, |v, b| v.wrapping_mul(31).wrapping_add(b as u32));
    let colors = [
        Color32::from_rgb(104, 82, 132),
        Color32::from_rgb(64, 112, 117),
        Color32::from_rgb(132, 91, 63),
        Color32::from_rgb(71, 93, 143),
        Color32::from_rgb(130, 72, 88),
    ];
    p.circle_filled(center, size / 2.0, colors[hash as usize % colors.len()]);
    if speaking {
        p.circle_stroke(center, size / 2.0 + 3.0, Stroke::new(3.0, GREEN));
    }
    let initial = name
        .chars()
        .next()
        .unwrap_or('?')
        .to_uppercase()
        .collect::<String>();
    p.text(
        center,
        egui::Align2::CENTER_CENTER,
        initial,
        egui::FontId::proportional(size * 0.44),
        TEXT,
    );
}
pub fn badge(p: &egui::Painter, rect: egui::Rect, text: &str, color: Color32) {
    p.rect_filled(rect, 4.0, color);
    p.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        text,
        egui::FontId::proportional(11.0),
        Color32::WHITE,
    );
}
