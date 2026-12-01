use iced::{
    Color, Element, Point, Size,
    widget::canvas::{LineCap, LineJoin, Path, Stroke},
};
#[cfg(not(target_os = "linux"))]
use {
    iced::{
        Rectangle, Renderer, Theme, mouse,
        widget::canvas::{self, Frame, Geometry},
    },
    std::cell::Cell,
};
#[cfg(target_os = "linux")]
mod raster;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(in crate::main_window) enum Icon {
    Chat,
    Search,
    Friends,
    Invite,
    Plus,
    More,
    ScreenShare,
    StopSharing,
    StreamFilter,
    Overlay,
    Grid,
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
    Back,
    ArrowLeft,
    ArrowRight,
    Reset,
    Eye,
    Phone,
    Hangup,
    Fullscreen,
    PopOut,
    Speaker,
    SpeakerMuted,
}

pub(in crate::main_window) fn icon<'a, Message: 'a>(
    kind: Icon,
    size: f32,
    color: Color,
) -> Element<'a, Message> {
    let drawing = IconDrawing { kind, color };
    #[cfg(target_os = "linux")]
    {
        iced::widget::image(raster::handle(drawing))
            .width(size)
            .height(size)
            .into()
    }
    #[cfg(not(target_os = "linux"))]
    {
        canvas::Canvas::new(drawing).width(size).height(size).into()
    }
}

struct IconDrawing {
    kind: Icon,
    color: Color,
}

#[derive(Default)]
#[cfg(not(target_os = "linux"))]
struct IconCache {
    geometry: canvas::Cache,
    style: Cell<Option<(Icon, Color)>>,
}

#[cfg(not(target_os = "linux"))]
impl<Message> canvas::Program<Message> for IconDrawing {
    type State = IconCache;

    fn draw(
        &self,
        state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let size = bounds.size();
        let style = Some((self.kind, self.color));
        if state.style.replace(style) != style {
            state.geometry.clear();
        }
        vec![
            state
                .geometry
                .draw(renderer, size, |frame| self.paint(frame, size)),
        ]
    }
}

trait Surface {
    fn stroke(&mut self, path: &Path, style: Stroke<'_>);
    fn fill(&mut self, path: &Path, color: Color);
}

#[cfg(not(target_os = "linux"))]
impl Surface for Frame {
    fn stroke(&mut self, path: &Path, style: Stroke<'_>) {
        Frame::stroke(self, path, style);
    }

    fn fill(&mut self, path: &Path, color: Color) {
        Frame::fill(self, path, color);
    }
}

impl IconDrawing {
    fn paint<Drawer: Surface>(&self, frame: &mut Drawer, size: Size) {
        let scale = size.width.min(size.height) / 22.0;
        let point = |x: f32, y: f32| {
            Point::new(
                (x + 11.0) * scale + (size.width - 22.0 * scale) * 0.5,
                (y + 11.0) * scale + (size.height - 22.0 * scale) * 0.5,
            )
        };
        let stroke = Stroke::default()
            .with_width(1.8 * scale)
            .with_color(self.color)
            .with_line_cap(LineCap::Round)
            .with_line_join(LineJoin::Round);
        let line = |frame: &mut Drawer, points: &[(f32, f32)]| {
            let path = Path::new(|builder| {
                builder.move_to(point(points[0].0, points[0].1));
                for &(x, y) in &points[1..] {
                    builder.line_to(point(x, y));
                }
            });
            frame.stroke(&path, stroke);
        };
        let circle = |frame: &mut Drawer, (x, y), radius| {
            frame.stroke(&Path::circle(point(x, y), radius * scale), stroke);
        };
        let rounded_rectangle = |x, y, width, height, radius: f32| {
            Path::rounded_rectangle(
                point(x, y),
                Size::new(width * scale, height * scale),
                (radius * scale).into(),
            )
        };

        match self.kind {
            Icon::Chat => {
                frame.stroke(&rounded_rectangle(-8.0, -7.0, 16.0, 11.0, 2.7), stroke);
                line(frame, &[(-5.0, 4.0), (-6.0, 8.0), (-1.0, 4.0)]);
            }
            Icon::ScreenShare | Icon::StopSharing => {
                frame.stroke(&rounded_rectangle(-9.0, -7.0, 18.0, 12.0, 2.0), stroke);
                line(frame, &[(0.0, 5.0), (0.0, 8.0)]);
                line(frame, &[(-4.0, 8.0), (4.0, 8.0)]);
                if self.kind == Icon::StopSharing {
                    line(frame, &[(-9.0, -9.0), (9.0, 9.0)]);
                }
            }
            Icon::StreamFilter => {
                frame.stroke(&rounded_rectangle(-9.0, -6.0, 18.0, 12.0, 2.0), stroke);
                line(
                    frame,
                    &[(-2.0, -3.0), (3.0, 0.0), (-2.0, 3.0), (-2.0, -3.0)],
                );
            }
            Icon::Overlay => {
                frame.stroke(&rounded_rectangle(-9.0, -7.0, 15.0, 12.0, 2.0), stroke);
                line(frame, &[(9.0, -3.0), (9.0, 8.0), (-5.0, 8.0)]);
            }
            Icon::Grid => {
                for (x, y) in [(-8.0, -8.0), (2.0, -8.0), (-8.0, 2.0), (2.0, 2.0)] {
                    frame.stroke(&rounded_rectangle(x, y, 6.0, 6.0, 1.0), stroke);
                }
            }
            Icon::Search => {
                circle(frame, (-2.0, -2.0), 5.5);
                line(frame, &[(2.0, 2.0), (8.0, 8.0)]);
            }
            Icon::Friends => {
                circle(frame, (-3.0, -4.0), 3.0);
                circle(frame, (6.0, -2.0), 2.5);
                line(frame, &[(-10.0, 7.0), (-8.0, 2.0), (2.0, 2.0), (4.0, 7.0)]);
                line(frame, &[(6.0, 3.0), (10.0, 7.0)]);
            }
            Icon::Invite => {
                circle(frame, (-3.0, -4.0), 3.4);
                line(frame, &[(-9.0, 7.0), (-7.0, 3.0), (1.0, 3.0), (3.0, 7.0)]);
                line(frame, &[(4.0, -1.0), (10.0, -1.0)]);
                line(frame, &[(7.5, -4.5), (7.5, 2.5)]);
            }
            Icon::Plus => {
                line(frame, &[(-7.0, 0.0), (7.0, 0.0)]);
                line(frame, &[(0.0, -7.0), (0.0, 7.0)]);
            }
            Icon::More => {
                for x in [-6.0, 0.0, 6.0] {
                    frame.fill(&Path::circle(point(x, 0.0), 1.4 * scale), self.color);
                }
            }
            Icon::Headphones | Icon::AudioOff => {
                line(
                    frame,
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
                    frame,
                    &[
                        (-7.0, -3.0),
                        (-7.0, 1.0),
                        (-4.0, 5.0),
                        (4.0, 5.0),
                        (7.0, 1.0),
                        (7.0, -3.0),
                    ],
                );
                line(frame, &[(0.0, 5.0), (0.0, 9.0)]);
                line(frame, &[(-4.0, 9.0), (4.0, 9.0)]);
            }
            Icon::Settings => {
                circle(frame, (0.0, 0.0), 6.0);
                circle(frame, (0.0, 0.0), 2.0);
                for segment in 0..8 {
                    let (y, x) = (segment as f32 * std::f32::consts::FRAC_PI_4).sin_cos();
                    line(frame, &[(x * 7.0, y * 7.0), (x * 10.0, y * 10.0)]);
                }
            }
            Icon::Send => {
                line(frame, &[(-6.0, 5.0), (6.0, -5.0)]);
                line(frame, &[(-3.0, -5.0), (6.0, -5.0), (6.0, 4.0)]);
            }
            Icon::Close => {
                line(frame, &[(-6.0, -6.0), (6.0, 6.0)]);
                line(frame, &[(-6.0, 6.0), (6.0, -6.0)]);
            }
            Icon::Pin => {
                line(
                    frame,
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
                line(frame, &[(-1.0, 1.0), (-8.0, 8.0)]);
            }
            Icon::Attachment => {
                let path = Path::new(|builder| {
                    builder.move_to(point(2.0, -4.0));
                    builder.line_to(point(-3.0, 1.0));
                    builder.quadratic_curve_to(point(-5.0, 3.0), point(-3.0, 5.0));
                    builder.quadratic_curve_to(point(-1.0, 7.0), point(1.0, 5.0));
                    builder.line_to(point(7.0, -1.0));
                    builder.quadratic_curve_to(point(10.0, -4.0), point(7.0, -7.0));
                    builder.quadratic_curve_to(point(4.0, -10.0), point(1.0, -7.0));
                    builder.line_to(point(-7.0, 1.0));
                });
                frame.stroke(&path, stroke);
            }
            Icon::Emoji => {
                circle(frame, (0.0, 0.0), 9.0);
                for x in [-3.0, 3.0] {
                    frame.fill(&Path::circle(point(x, -2.0), 1.1 * scale), self.color);
                }
                line(frame, &[(-4.0, 2.0), (-2.0, 4.0), (2.0, 4.0), (4.0, 2.0)]);
            }
            Icon::Back => line(frame, &[(5.0, -7.0), (-3.0, 0.0), (5.0, 7.0)]),
            Icon::ArrowLeft | Icon::ArrowRight => {
                let direction = if self.kind == Icon::ArrowLeft {
                    -1.0
                } else {
                    1.0
                };
                line(frame, &[(-7.0, 0.0), (7.0, 0.0)]);
                line(
                    frame,
                    &[
                        (2.0 * direction, -5.0),
                        (7.0 * direction, 0.0),
                        (2.0 * direction, 5.0),
                    ],
                );
            }
            Icon::Reset => {
                let arc = Path::new(|builder| {
                    builder.move_to(point(-6.0, 4.5));
                    builder.quadratic_curve_to(point(-3.9, 8.0), point(0.0, 8.0));
                    builder.quadratic_curve_to(point(8.0, 8.0), point(8.0, 0.0));
                    builder.quadratic_curve_to(point(8.0, -8.0), point(0.0, -8.0));
                    builder.quadratic_curve_to(point(-5.0, -8.0), point(-7.0, -3.0));
                });
                frame.stroke(&arc, stroke);
                line(frame, &[(-7.0, -8.0), (-7.0, -3.0), (-2.0, -3.0)]);
            }
            Icon::Eye => {
                line(
                    frame,
                    &[
                        (-10.0, 0.0),
                        (-5.0, -4.5),
                        (5.0, -4.5),
                        (10.0, 0.0),
                        (5.0, 4.5),
                        (-5.0, 4.5),
                        (-10.0, 0.0),
                    ],
                );
                frame.fill(&Path::circle(point(0.0, 0.0), 2.3 * scale), self.color);
            }
            Icon::Phone => {
                let handset = Path::new(|path| {
                    path.move_to(point(-6.0, -8.0));
                    path.quadratic_curve_to(point(-10.0, -7.0), point(-7.5, -1.0));
                    path.quadratic_curve_to(point(-4.0, 5.5), point(2.0, 8.0));
                    path.quadratic_curve_to(point(7.0, 10.0), point(8.0, 5.0));
                    path.line_to(point(4.0, 2.0));
                    path.line_to(point(1.5, 4.0));
                    path.quadratic_curve_to(point(-2.0, 2.0), point(-4.0, -1.5));
                    path.line_to(point(-2.0, -4.0));
                    path.close();
                });
                frame.stroke(&handset, stroke);
            }
            Icon::Hangup => {
                let handset = Path::new(|path| {
                    path.move_to(point(-9.0, 4.0));
                    path.line_to(point(-8.0, 0.0));
                    path.quadratic_curve_to(point(0.0, -6.0), point(8.0, 0.0));
                    path.line_to(point(9.0, 4.0));
                });
                frame.stroke(&handset, stroke.with_width(4.0 * scale));
            }
            Icon::Fullscreen => {
                for (x, y) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
                    line(
                        frame,
                        &[(x * 4.0, y * 9.0), (x * 9.0, y * 9.0), (x * 9.0, y * 4.0)],
                    );
                }
            }
            Icon::PopOut => {
                line(
                    frame,
                    &[
                        (-2.0, -7.0),
                        (-8.0, -7.0),
                        (-8.0, 8.0),
                        (7.0, 8.0),
                        (7.0, 2.0),
                    ],
                );
                line(frame, &[(-2.0, 2.0), (8.0, -8.0)]);
                line(frame, &[(2.0, -8.0), (8.0, -8.0), (8.0, -2.0)]);
            }
            Icon::Speaker | Icon::SpeakerMuted => {
                line(
                    frame,
                    &[
                        (-9.0, -3.0),
                        (-5.0, -3.0),
                        (0.0, -7.0),
                        (0.0, 7.0),
                        (-5.0, 3.0),
                        (-9.0, 3.0),
                        (-9.0, -3.0),
                    ],
                );
                if matches!(self.kind, Icon::SpeakerMuted) {
                    line(frame, &[(3.0, -3.0), (9.0, 3.0)]);
                    line(frame, &[(9.0, -3.0), (3.0, 3.0)]);
                } else {
                    line(frame, &[(3.0, -3.0), (5.0, -2.0), (5.0, 2.0), (3.0, 3.0)]);
                    line(frame, &[(6.0, -6.0), (10.0, -3.0), (10.0, 3.0), (6.0, 6.0)]);
                }
            }
        }
        if matches!(self.kind, Icon::MicOff | Icon::AudioOff) {
            line(frame, &[(-9.0, -9.0), (9.0, 9.0)]);
        }
    }
}
