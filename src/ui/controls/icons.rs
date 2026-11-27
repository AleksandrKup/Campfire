use eframe::egui::{self, Color32, Pos2, Stroke, Vec2};

#[derive(Clone, Copy)]
pub enum Icon {
    Microphone,
    Sound,
    Speaker,
    SpeakerMuted,
    Settings,
    Share,
    Eye,
    Hangup,
    Plus,
    Close,
    Fullscreen,
    PopOut,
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
        Icon::Close => {
            line([-5.0, -5.0], [5.0, 5.0]);
            line([5.0, -5.0], [-5.0, 5.0]);
        }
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
        Icon::Speaker | Icon::SpeakerMuted => {
            painter.add(egui::Shape::closed_line(
                [
                    [-9.0, -3.0],
                    [-5.0, -3.0],
                    [0.0, -7.0],
                    [0.0, 7.0],
                    [-5.0, 3.0],
                    [-9.0, 3.0],
                ]
                .map(|[x, y]| center + egui::vec2(x, y))
                .to_vec(),
                stroke,
            ));
            if matches!(icon, Icon::SpeakerMuted) {
                line([3.0, -3.0], [9.0, 3.0]);
                line([9.0, -3.0], [3.0, 3.0]);
            } else {
                for wave in [
                    [[3.0, -3.0], [5.0, -2.0], [5.0, 2.0], [3.0, 3.0]],
                    [[6.0, -6.0], [10.0, -3.0], [10.0, 3.0], [6.0, 6.0]],
                ] {
                    painter.add(egui::epaint::CubicBezierShape::from_points_stroke(
                        wave.map(|[x, y]| center + egui::vec2(x, y)),
                        false,
                        Color32::TRANSPARENT,
                        stroke,
                    ));
                }
            }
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
        Icon::Eye => {
            painter.add(egui::Shape::closed_line(
                vec![
                    center + egui::vec2(-10.0, 0.0),
                    center + egui::vec2(-5.0, -4.5),
                    center + egui::vec2(5.0, -4.5),
                    center + egui::vec2(10.0, 0.0),
                    center + egui::vec2(5.0, 4.5),
                    center + egui::vec2(-5.0, 4.5),
                ],
                stroke,
            ));
            painter.circle_filled(center, 2.3, color);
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
        Icon::PopOut => {
            line([-8.0, -7.0], [-8.0, 8.0]);
            line([-8.0, 8.0], [7.0, 8.0]);
            line([7.0, 8.0], [7.0, 2.0]);
            line([-8.0, -7.0], [-2.0, -7.0]);
            line([-2.0, 2.0], [8.0, -8.0]);
            line([2.0, -8.0], [8.0, -8.0]);
            line([8.0, -8.0], [8.0, -2.0]);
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
