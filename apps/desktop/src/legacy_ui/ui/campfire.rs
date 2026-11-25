use eframe::egui::{self, Color32, Stroke};
use std::time::Duration;

/// A small procedural fire: no external assets, timers or background workers.
pub(crate) fn show(interface: &mut egui::Ui, reduced_motion: bool) {
    let (rectangle, response) =
        interface.allocate_exact_size(egui::vec2(128.0, 112.0), egui::Sense::hover());
    response.on_hover_text("Campfire — собирайтесь у костра");
    if !interface.is_rect_visible(rectangle) {
        return;
    }
    let animated =
        !reduced_motion && interface.input(|input| input.viewport().focused.unwrap_or(true));
    let time = if animated {
        interface.input(|input| input.time) as f32
    } else {
        0.0
    };
    let painter = interface.painter_at(rectangle);
    let base = rectangle.center_bottom() - egui::vec2(0.0, 19.0);
    let pulse = (time * 3.1).sin();
    for radius in [48.0, 39.0, 30.0] {
        painter.circle_filled(
            base - egui::vec2(0.0, 18.0),
            radius + pulse,
            Color32::from_rgba_unmultiplied(255, 124, 39, 9),
        );
    }
    for horizontal in [-38.0, -21.0, 0.0, 21.0, 38.0] {
        painter.circle_filled(
            base + egui::vec2(horizontal, 10.0 - horizontal.abs() * 0.08),
            6.0,
            Color32::from_rgb(74, 73, 76),
        );
    }
    for (horizontal, height, width, lean, speed, color) in [
        (
            -17.0,
            43.0,
            15.0,
            -10.0,
            2.3,
            Color32::from_rgb(238, 81, 34),
        ),
        (14.0, 48.0, 17.0, 13.0, 2.8, Color32::from_rgb(250, 102, 35)),
        (-2.0, 66.0, 23.0, -5.0, 1.9, Color32::from_rgb(255, 137, 40)),
        (
            -15.0,
            31.0,
            12.0,
            -9.0,
            3.7,
            Color32::from_rgb(255, 183, 60),
        ),
        (12.0, 37.0, 14.0, 8.0, 3.1, Color32::from_rgb(255, 196, 72)),
        (-3.0, 45.0, 13.0, 5.0, 2.6, Color32::from_rgb(255, 215, 100)),
        (4.0, 25.0, 11.0, -4.0, 4.1, Color32::from_rgb(255, 239, 163)),
    ] {
        let sway = lean + (time * speed + horizontal).sin() * 7.0;
        let height = height + (time * speed * 1.7 + horizontal).sin() * 5.0;
        let mut outline = Vec::with_capacity(50);
        for direction in [-1.0, 1.0] {
            for index in 0..=24 {
                let progress = if direction < 0.0 { index } else { 24 - index } as f32 / 24.0;
                let spread = (std::f32::consts::PI * progress).sin().max(0.0).powf(0.75)
                    * width
                    * (1.0 - progress * 0.6);
                outline.push(
                    base + egui::vec2(horizontal, 0.0)
                        + egui::vec2(
                            sway * progress * progress + direction * spread,
                            -height * progress,
                        ),
                );
            }
        }
        painter.add(egui::Shape::convex_polygon(outline, color, Stroke::NONE));
    }
    for direction in [-1.0, 1.0] {
        let ends = [
            base + egui::vec2(-32.0, direction * 7.0 + 3.0),
            base + egui::vec2(32.0, -direction * 7.0 + 3.0),
        ];
        painter.line_segment(ends, Stroke::new(12.0, Color32::from_rgb(112, 64, 39)));
        painter.line_segment(ends, Stroke::new(3.0, Color32::from_rgb(168, 106, 57)));
        for end in ends {
            painter.circle_filled(end, 5.5, Color32::from_rgb(181, 126, 74));
            painter.circle_stroke(end, 2.5, Stroke::new(1.0, Color32::from_rgb(117, 70, 42)));
        }
    }
    for horizontal in [-16.0, -6.0, 5.0, 17.0] {
        painter.circle_filled(
            base + egui::vec2(horizontal, -1.0),
            2.0,
            Color32::from_rgb(255, 141, 47),
        );
    }
    for index in 0..7 {
        let progress = (time * 0.32 + index as f32 * 0.147).fract();
        let horizontal =
            ((time * 1.4 + index as f32 * 2.1).sin() * 9.0) + (index as f32 - 3.0) * 7.0;
        painter.circle_filled(
            base + egui::vec2(horizontal, -30.0 - progress * 54.0),
            1.2 * (1.0 - progress) + 0.4,
            Color32::from_rgba_unmultiplied(255, 194, 100, ((1.0 - progress) * 210.0) as u8),
        );
    }
    if animated {
        interface
            .ctx()
            .request_repaint_after(Duration::from_millis(33));
    }
}
