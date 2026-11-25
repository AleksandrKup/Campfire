use iced::{
    Color, Element, Point, Rectangle, Renderer, Size, Theme, Vector, mouse,
    widget::canvas::{self, Frame, Geometry, LineCap, LineJoin, Path, Stroke},
};

#[derive(Clone, Copy)]
pub(in crate::main_window) enum Icon {
    Chat,
    Search,
    Friends,
    Invite,
    Plus,
    More,
    Headphones,
    Mic,
    MicOff,
    AudioOff,
    Settings,
    Send,
    Close,
    Pin,
    Attachment,
    Emoji,
}

pub(in crate::main_window) fn icon<'a, Message: 'a>(
    kind: Icon,
    size: f32,
    color: Color,
) -> Element<'a, Message> {
    canvas::Canvas::new(IconDrawing { kind, color })
        .width(size)
        .height(size)
        .into()
}

struct IconDrawing {
    kind: Icon,
    color: Color,
}

impl<Message> canvas::Program<Message> for IconDrawing {
    type State = ();

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        frame.translate(Vector::new(bounds.width * 0.5, bounds.height * 0.5));
        frame.scale(bounds.width.min(bounds.height) / 22.0);
        let stroke = Stroke::default()
            .with_width(1.8)
            .with_color(self.color)
            .with_line_cap(LineCap::Round)
            .with_line_join(LineJoin::Round);
        let line = |frame: &mut Frame, points: &[(f32, f32)]| {
            let path = Path::new(|builder| {
                builder.move_to(points[0].into());
                for &point in &points[1..] {
                    builder.line_to(point.into());
                }
            });
            frame.stroke(&path, stroke);
        };
        let circle = |frame: &mut Frame, point: (f32, f32), radius| {
            frame.stroke(&Path::circle(point.into(), radius), stroke);
        };
        let rounded_rectangle = |x, y, width, height, radius: f32| {
            Path::rounded_rectangle(Point::new(x, y), Size::new(width, height), radius.into())
        };

        match self.kind {
            Icon::Chat => {
                frame.stroke(&rounded_rectangle(-8.0, -7.0, 16.0, 11.0, 2.7), stroke);
                line(&mut frame, &[(-5.0, 4.0), (-6.0, 8.0), (-1.0, 4.0)]);
            }
            Icon::Search => {
                circle(&mut frame, (-2.0, -2.0), 5.5);
                line(&mut frame, &[(2.0, 2.0), (8.0, 8.0)]);
            }
            Icon::Friends => {
                circle(&mut frame, (-3.0, -4.0), 3.0);
                circle(&mut frame, (6.0, -2.0), 2.5);
                line(
                    &mut frame,
                    &[(-10.0, 7.0), (-8.0, 2.0), (2.0, 2.0), (4.0, 7.0)],
                );
                line(&mut frame, &[(6.0, 3.0), (10.0, 7.0)]);
            }
            Icon::Invite => {
                circle(&mut frame, (-3.0, -4.0), 3.4);
                line(
                    &mut frame,
                    &[(-9.0, 7.0), (-7.0, 3.0), (1.0, 3.0), (3.0, 7.0)],
                );
                line(&mut frame, &[(4.0, -1.0), (10.0, -1.0)]);
                line(&mut frame, &[(7.5, -4.5), (7.5, 2.5)]);
            }
            Icon::Plus => {
                line(&mut frame, &[(-7.0, 0.0), (7.0, 0.0)]);
                line(&mut frame, &[(0.0, -7.0), (0.0, 7.0)]);
            }
            Icon::More => {
                for x in [-6.0, 0.0, 6.0] {
                    frame.fill(&Path::circle(Point::new(x, 0.0), 1.4), self.color);
                }
            }
            Icon::Headphones | Icon::AudioOff => {
                line(
                    &mut frame,
                    &[
                        (-5.0, 0.0),
                        (-5.0, -5.0),
                        (0.0, -8.0),
                        (5.0, -5.0),
                        (5.0, 0.0),
                    ],
                );
                for x in [-8.0, 4.0] {
                    frame.fill(&rounded_rectangle(x, -1.0, 4.0, 8.0, 2.0), self.color);
                }
            }
            Icon::Mic | Icon::MicOff => {
                frame.stroke(&rounded_rectangle(-3.0, -8.0, 6.0, 11.0, 3.0), stroke);
                line(
                    &mut frame,
                    &[
                        (-7.0, -3.0),
                        (-7.0, 1.0),
                        (-4.0, 5.0),
                        (4.0, 5.0),
                        (7.0, 1.0),
                        (7.0, -3.0),
                    ],
                );
                line(&mut frame, &[(0.0, 5.0), (0.0, 9.0)]);
                line(&mut frame, &[(-4.0, 9.0), (4.0, 9.0)]);
            }
            Icon::Settings => {
                circle(&mut frame, (0.0, 0.0), 6.0);
                circle(&mut frame, (0.0, 0.0), 2.0);
                for segment in 0..8 {
                    let (y, x) = (segment as f32 * std::f32::consts::FRAC_PI_4).sin_cos();
                    line(&mut frame, &[(x * 7.0, y * 7.0), (x * 10.0, y * 10.0)]);
                }
            }
            Icon::Send => {
                line(&mut frame, &[(-6.0, 5.0), (6.0, -5.0)]);
                line(&mut frame, &[(-3.0, -5.0), (6.0, -5.0), (6.0, 4.0)]);
            }
            Icon::Close => {
                line(&mut frame, &[(-6.0, -6.0), (6.0, 6.0)]);
                line(&mut frame, &[(-6.0, 6.0), (6.0, -6.0)]);
            }
            Icon::Pin => {
                line(
                    &mut frame,
                    &[
                        (3.0, -9.0),
                        (9.0, -3.0),
                        (5.0, -2.0),
                        (2.0, 4.0),
                        (-4.0, -2.0),
                        (2.0, -5.0),
                        (3.0, -9.0),
                    ],
                );
                line(&mut frame, &[(-1.0, 1.0), (-8.0, 8.0)]);
            }
            Icon::Attachment => {
                let path = Path::new(|builder| {
                    builder.move_to(Point::new(2.0, -4.0));
                    builder.line_to(Point::new(-3.0, 1.0));
                    builder.quadratic_curve_to(Point::new(-5.0, 3.0), Point::new(-3.0, 5.0));
                    builder.quadratic_curve_to(Point::new(-1.0, 7.0), Point::new(1.0, 5.0));
                    builder.line_to(Point::new(7.0, -1.0));
                    builder.quadratic_curve_to(Point::new(10.0, -4.0), Point::new(7.0, -7.0));
                    builder.quadratic_curve_to(Point::new(4.0, -10.0), Point::new(1.0, -7.0));
                    builder.line_to(Point::new(-7.0, 1.0));
                });
                frame.stroke(&path, stroke);
            }
            Icon::Emoji => {
                circle(&mut frame, (0.0, 0.0), 9.0);
                for x in [-3.0, 3.0] {
                    frame.fill(&Path::circle(Point::new(x, -2.0), 1.1), self.color);
                }
                line(
                    &mut frame,
                    &[(-4.0, 2.0), (-2.0, 4.0), (2.0, 4.0), (4.0, 2.0)],
                );
            }
        }
        if matches!(self.kind, Icon::MicOff | Icon::AudioOff) {
            line(&mut frame, &[(-9.0, -9.0), (9.0, 9.0)]);
        }
        vec![frame.into_geometry()]
    }
}
