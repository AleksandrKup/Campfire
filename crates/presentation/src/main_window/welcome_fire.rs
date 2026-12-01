use super::Message;
use iced::{Color, Element, Point, Rectangle, Renderer, Theme, Vector, mouse, widget::canvas};

pub(super) fn view(seconds: f32) -> Element<'static, Message> {
    canvas::Canvas::new(Fire { seconds })
        .width(128)
        .height(112)
        .into()
}

struct Fire {
    seconds: f32,
}

impl canvas::Program<Message> for Fire {
    type State = ();

    fn draw(
        &self,
        _state: &(),
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let base = Point::new(bounds.width / 2.0, bounds.height - 19.0);
        for radius in [48.0, 39.0, 30.0] {
            frame.fill(
                &canvas::Path::circle(
                    base + Vector::new(0.0, -18.0),
                    radius + (self.seconds * 3.1).sin(),
                ),
                Color::from_rgba8(255, 124, 39, 0.045),
            );
        }
        for horizontal in [-38.0_f32, -21.0, 0.0, 21.0, 38.0] {
            frame.fill(
                &canvas::Path::circle(
                    base + Vector::new(horizontal, 10.0 - horizontal.abs() * 0.08),
                    6.0,
                ),
                Color::from_rgb8(74, 73, 76),
            );
        }
        for (horizontal, height, width, lean, speed, color) in [
            (-17.0, 43.0, 15.0, -10.0, 2.3, Color::from_rgb8(238, 81, 34)),
            (14.0, 48.0, 17.0, 13.0, 2.8, Color::from_rgb8(250, 102, 35)),
            (-2.0, 66.0, 23.0, -5.0, 1.9, Color::from_rgb8(255, 137, 40)),
            (-15.0, 31.0, 12.0, -9.0, 3.7, Color::from_rgb8(255, 183, 60)),
            (12.0, 37.0, 14.0, 8.0, 3.1, Color::from_rgb8(255, 196, 72)),
            (-3.0, 45.0, 13.0, 5.0, 2.6, Color::from_rgb8(255, 215, 100)),
            (4.0, 25.0, 11.0, -4.0, 4.1, Color::from_rgb8(255, 239, 163)),
        ] {
            let sway = lean + (self.seconds * speed + horizontal).sin() * 7.0;
            let height = height + (self.seconds * speed * 1.7 + horizontal).sin() * 5.0;
            let root = base + Vector::new(horizontal, 0.0);
            let outline = canvas::Path::new(|path| {
                path.move_to(root);
                for direction in [-1.0, 1.0] {
                    for index in 1..=16 {
                        let progress =
                            if direction < 0.0 { index } else { 16 - index } as f32 / 16.0;
                        let spread = (std::f32::consts::PI * progress).sin().max(0.0).powf(0.75)
                            * width
                            * (1.0 - progress * 0.6);
                        path.line_to(
                            root + Vector::new(
                                sway * progress * progress + direction * spread,
                                -height * progress,
                            ),
                        );
                    }
                }
                path.close();
            });
            frame.fill(&outline, color);
        }
        for direction in [-1.0, 1.0] {
            let start = base + Vector::new(-32.0, direction * 7.0 + 3.0);
            let end = base + Vector::new(32.0, -direction * 7.0 + 3.0);
            let log = canvas::Path::line(start, end);
            frame.stroke(
                &log,
                canvas::Stroke::default()
                    .with_width(12.0)
                    .with_color(Color::from_rgb8(112, 64, 39)),
            );
            frame.stroke(
                &log,
                canvas::Stroke::default()
                    .with_width(3.0)
                    .with_color(Color::from_rgb8(168, 106, 57)),
            );
            for point in [start, end] {
                frame.fill(
                    &canvas::Path::circle(point, 5.5),
                    Color::from_rgb8(181, 126, 74),
                );
                frame.stroke(
                    &canvas::Path::circle(point, 2.5),
                    canvas::Stroke::default().with_color(Color::from_rgb8(117, 70, 42)),
                );
            }
        }
        for index in 0..7 {
            let index = index as f32;
            let progress = (self.seconds * 0.32 + index * 0.147).fract();
            let horizontal = (self.seconds * 1.4 + index * 2.1).sin() * 9.0 + (index - 3.0) * 7.0;
            frame.fill(
                &canvas::Path::circle(
                    base + Vector::new(horizontal, -32.0 - progress * 52.0),
                    1.2 * (1.0 - progress) + 0.4,
                ),
                Color::from_rgba8(255, 194, 100, (1.0 - progress) * 0.82),
            );
        }
        vec![frame.into_geometry()]
    }
}
