use super::{Message, appearance::Clock};
use iced::{
    Color, Element, Event, Point, Rectangle, Renderer, Theme, Vector, mouse, widget::canvas, window,
};
use std::time::Duration;

pub(super) fn view(clock: impl Into<Clock>) -> Element<'static, Message> {
    canvas::Canvas::new(Fire {
        clock: clock.into(),
    })
    .width(128)
    .height(112)
    .into()
}

struct Fire {
    clock: Clock,
}

#[derive(Default)]
struct State {
    seconds: f32,
    #[cfg(windows)]
    layer: super::appearance::motion::Layer<()>,
}

impl canvas::Program<Message> for Fire {
    type State = State;

    fn update(
        &self,
        state: &mut Self::State,
        event: &Event,
        _bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Option<canvas::Action<Message>> {
        let Event::Window(window::Event::RedrawRequested(now)) = event else {
            return None;
        };
        state.seconds = self.clock.start.map_or(0., |start| {
            now.saturating_duration_since(start).as_secs_f32()
        });
        #[cfg(windows)]
        if state
            .layer
            .update(self.clock.target.as_ref(), (), _bounds, *now, || {
                sprites(_bounds.size(), state.seconds)
            })
        {
            return None;
        }
        self.clock
            .start
            .map(|_| canvas::Action::request_redraw_at(*now + Duration::from_millis(33)))
    }

    fn draw(
        &self,
        state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        #[cfg(windows)]
        if state.layer.active() {
            return Vec::new();
        }
        let seconds = state.seconds;
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let base = Point::new(bounds.width / 2.0, bounds.height - 19.0);
        hearth(&mut frame, base, seconds);
        for (horizontal, height, width, lean, speed, color) in flames() {
            let sway = lean + (seconds * speed + horizontal).sin() * 7.0;
            let height = height + (seconds * speed * 1.7 + horizontal).sin() * 5.0;
            flame(
                &mut frame,
                base + Vector::new(horizontal, 0.),
                height,
                width,
                sway,
                color,
            );
        }
        logs(&mut frame, base);
        for index in 0..7 {
            let index = index as f32;
            let progress = (seconds * 0.32 + index * 0.147).fract();
            let horizontal = (seconds * 1.4 + index * 2.1).sin() * 9.0 + (index - 3.0) * 7.0;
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

fn flames() -> [(f32, f32, f32, f32, f32, Color); 7] {
    [
        (-17.0, 43.0, 15.0, -10.0, 2.3, Color::from_rgb8(238, 81, 34)),
        (14.0, 48.0, 17.0, 13.0, 2.8, Color::from_rgb8(250, 102, 35)),
        (-2.0, 66.0, 23.0, -5.0, 1.9, Color::from_rgb8(255, 137, 40)),
        (-15.0, 31.0, 12.0, -9.0, 3.7, Color::from_rgb8(255, 183, 60)),
        (12.0, 37.0, 14.0, 8.0, 3.1, Color::from_rgb8(255, 196, 72)),
        (-3.0, 45.0, 13.0, 5.0, 2.6, Color::from_rgb8(255, 215, 100)),
        (4.0, 25.0, 11.0, -4.0, 4.1, Color::from_rgb8(255, 239, 163)),
    ]
}

fn hearth(frame: &mut canvas::Frame, base: Point, seconds: f32) {
    for radius in [48.0, 39.0, 30.0] {
        frame.fill(
            &canvas::Path::circle(
                base + Vector::new(0.0, -18.0),
                radius + (seconds * 3.1).sin(),
            ),
            Color::from_rgba8(255, 124, 39, 0.045),
        );
    }
    stones(frame, base);
}

fn stones(frame: &mut canvas::Frame, base: Point) {
    for horizontal in [-38.0_f32, -21.0, 0.0, 21.0, 38.0] {
        frame.fill(
            &canvas::Path::circle(
                base + Vector::new(horizontal, 10.0 - horizontal.abs() * 0.08),
                6.0,
            ),
            Color::from_rgb8(74, 73, 76),
        );
    }
}

fn flame(frame: &mut canvas::Frame, root: Point, height: f32, width: f32, sway: f32, color: Color) {
    let outline = canvas::Path::new(|path| {
        path.move_to(root);
        for direction in [-1.0, 1.0] {
            for index in 1..=16 {
                let progress = if direction < 0.0 { index } else { 16 - index } as f32 / 16.0;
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

fn logs(frame: &mut canvas::Frame, base: Point) {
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
}

#[cfg(windows)]
fn sprites(
    size: iced::Size,
    seconds: f32,
) -> Vec<campfire_application::live_video::motion::Sprite> {
    use super::appearance::motion::{sprite, wave};
    use campfire_application::live_video::motion::{Curve, Transform};
    use iced::Size;
    let base = Point::new(size.width * 0.5, size.height - 19.);
    let mut sprites = Vec::new();
    // The WGPU canvas blends the three halos in linear light. For BGRA
    // composition, use their equivalent per-ring coverage on the dark
    // welcome background, from the outer edge to the center.
    for (radius, green, alpha) in [(48., 90, 0.176), (39., 109, 0.115), (30., 115, 0.095)] {
        let center = radius + 1.;
        let mut glow = sprite(
            Size::new(2. * center, 2. * center),
            Curve::Fixed(base.x - center),
            Curve::Fixed(base.y - 18. - center),
            |frame| {
                frame.fill(
                    &canvas::Path::circle(Point::new(center, center), radius),
                    Color::from_rgba8(255, green, 36, alpha),
                )
            },
        );
        glow.transform = Some(Transform::Scale {
            pivot: [center, center],
            factor: wave(1., 1. / radius, 3.1, seconds * 3.1),
        });
        sprites.push(glow);
    }
    sprites.push(sprite(
        Size::new(96., 16.),
        Curve::Fixed(base.x - 48.),
        Curve::Fixed(base.y + 1.),
        |frame| stones(frame, Point::new(48., -1.)),
    ));
    for (x, height, width, lean, speed, color) in flames() {
        let pivot = Point::new(30., height + 1.);
        // Anchor the changing height at the base. The affine sway uses
        // t - 1/8 for t², within 7/8 of a logical pixel along the outline.
        let sway = |mean, amplitude| wave(mean, amplitude, speed, seconds * speed + x);
        let rise = |mean, amplitude| wave(mean, amplitude, speed * 1.7, seconds * speed * 1.7 + x);
        let mut piece = sprite(
            Size::new(60., height + 2.),
            sway(base.x + x - pivot.x, 7. * (pivot.y / height - 0.125)),
            rise(base.y - pivot.y, -5. * pivot.y / height),
            |frame| flame(frame, pivot, height, width, lean, color),
        );
        piece.transform = Some(Transform::ShearStretch {
            skew: sway(0., -7. / height),
            height: rise(1., 5. / height),
        });
        sprites.push(piece);
    }
    sprites.push(sprite(
        Size::new(80., 32.),
        Curve::Fixed(base.x - 40.),
        Curve::Fixed(base.y - 12.),
        |frame| logs(frame, Point::new(40., 12.)),
    ));
    for index in 0..7 {
        let index = index as f32;
        let progress = (seconds * 0.32 + index * 0.147).fract();
        let mut spark = sprite(
            Size::new(4., 4.),
            wave(
                base.x + (index - 3.) * 7. - 2.,
                9.,
                1.4,
                seconds * 1.4 + index * 2.1,
            ),
            Curve::Loop {
                start: base.y - 34.,
                distance: -52.,
                period: 1. / 0.32,
                progress,
            },
            |frame| {
                frame.fill(
                    &canvas::Path::circle(Point::new(2., 2.), 1.6),
                    Color::from_rgb8(255, 194, 100),
                )
            },
        );
        spark.transform = Some(Transform::Scale {
            pivot: [2., 2.],
            factor: Curve::Loop {
                start: 1.,
                distance: -0.75,
                period: 1. / 0.32,
                progress,
            },
        });
        spark.opacity = Curve::Loop {
            start: 0.82,
            distance: -0.82,
            period: 1. / 0.32,
            progress,
        };
        sprites.push(spark);
    }
    sprites
}

// The native compositor deforms each flame from its painted shape. Compare
// its motion to the canvas path, including the phase when a dialog closes.
#[cfg(all(test, windows))]
#[test]
fn composed_fire_matches_the_canvas_outline_to_within_one_pixel() {
    use campfire_application::live_video::motion::{Curve, Transform};
    let size = iced::Size::new(128., 112.);
    let start = 2.71;
    let art = sprites(size, start);
    let mut pieces = art.iter().filter_map(|piece| match piece.transform {
        Some(Transform::ShearStretch { skew, height }) => Some((piece, skew, height)),
        _ => None,
    });
    for (offset, height, _, lean, speed, _) in flames() {
        let (piece, shear, stretch) = pieces.next().expect("each flame has a native layer");
        for sample in 0..120 {
            let time = sample as f32 * 0.05;
            let value = |curve| match curve {
                Curve::Sine {
                    mean,
                    amplitude,
                    radians_per_second,
                    phase,
                } => mean + amplitude * (time * radians_per_second + phase).sin(),
                _ => panic!("a flame must have continuous motion"),
            };
            let seconds = start + time;
            let sway = lean + 7. * (seconds * speed + offset).sin();
            let rise = height + 5. * (seconds * speed * 1.7 + offset).sin();
            for index in 0..=16 {
                let fraction = index as f32 / 16.;
                let local_y = height + 1. - fraction * height;
                let x =
                    value(piece.left) + 30. + lean * fraction * fraction + local_y * value(shear);
                let y = value(piece.top) + local_y * value(stretch);
                assert!((x - (64. + offset + sway * fraction * fraction)).abs() < 1.);
                assert!((y - (93. - rise * fraction)).abs() < 0.001);
            }
        }
    }
    assert!(pieces.next().is_none());
}
