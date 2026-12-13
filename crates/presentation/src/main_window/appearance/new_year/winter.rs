//! The welcome scene is behind the controls. Room decorations stay inside
//! the free part of the room rail; chat and video never get a snow layer.
mod forest;
mod ornaments;
mod snow;

use super::{
    GOLD, Rgb, SNOW,
    animation::{dot, shine},
};
use iced::{
    Color, Element, Event, Length, Point, Rectangle, Renderer, Size, Theme, Vector, mouse,
    widget::canvas::{self, Frame, Path, Stroke, gradient},
    window,
};
use std::time::Instant;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Place {
    Welcome,
    Rail,
    Corner,
}

struct Winter {
    place: Place,
    clock: Option<Instant>,
}

/// The title is laid out first. If it needs this space, the artwork
/// shrinks away instead of wrapping or truncating the participant count.
pub(in crate::main_window) fn corner<'a, Message: 'a>(
    clock: Option<Instant>,
) -> Element<'a, Message> {
    canvas::Canvas::new(Winter {
        place: Place::Corner,
        clock,
    })
    .width(64)
    .height(Length::Fill)
    .into()
}

pub(in crate::main_window) fn sky<'a, Message: 'a>(clock: Option<Instant>) -> Element<'a, Message> {
    canvas::Canvas::new(Winter {
        place: Place::Welcome,
        clock,
    })
    .width(Length::Fill)
    .height(Length::Fill)
    .into()
}

pub(in crate::main_window) fn over_tree<'a, Message: 'a>(
    clock: Option<Instant>,
) -> Element<'a, Message> {
    canvas::Canvas::new(Winter {
        place: Place::Rail,
        clock,
    })
    .width(Length::Fill)
    .height(Length::Fill)
    .into()
}

#[derive(Default)]
struct Layers {
    frame: u64,
    still: canvas::Cache,
    moving: canvas::Cache,
}

impl<Message> canvas::Program<Message> for Winter {
    type State = Layers;

    fn update(
        &self,
        state: &mut Layers,
        event: &Event,
        _: Rectangle,
        _: mouse::Cursor,
    ) -> Option<canvas::Action<Message>> {
        if let Event::Window(window::Event::RedrawRequested(now)) = event {
            let frame = self
                .clock
                .map_or(0, |start| super::animation::frame_number(start, *now));
            if state.frame != frame {
                state.frame = frame;
                state.moving.clear();
            }
        }
        // The campfire or the sidebar strand schedules the only redraw.
        None
    }

    fn draw(
        &self,
        state: &Layers,
        renderer: &Renderer,
        _: &Theme,
        bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let size = bounds.size();
        if self.place == Place::Corner && (size.width < 62. || size.height < 54.) {
            return Vec::new();
        }
        let time = super::animation::seconds(state.frame);
        let still = state.still.draw(renderer, size, |frame| {
            if self.place == Place::Welcome {
                forest::landscape(frame);
            }
            ornaments::branches(frame, self.place);
        });
        let moving = state.moving.draw(renderer, size, |frame| {
            if self.place == Place::Welcome {
                forest::lights(frame, time);
            }
            snow::paint(frame, self.place, time);
            ornaments::hanging(frame, self.place, time);
        });
        vec![still, moving]
    }
}

fn tint([red, green, blue]: Rgb, alpha: f32) -> Color {
    Color::from_rgba8(red, green, blue, alpha)
}

fn polygon(frame: &mut Frame, points: &[(f32, f32)], color: Color) {
    let shape = Path::new(|path| {
        path.move_to(Point::new(points[0].0, points[0].1));
        for &(x, y) in &points[1..] {
            path.line_to(Point::new(x, y));
        }
        path.close();
    });
    frame.fill(&shape, color);
}

fn line(frame: &mut Frame, a: Point, b: Point, width: f32, color: Color) {
    frame.stroke(
        &Path::line(a, b),
        Stroke::default().with_width(width).with_color(color),
    );
}

/// No branches or hills in the vertical space needed by the central action.
fn scale(size: Size) -> f32 {
    (size.width / 760.)
        .min((size.height - 272.) / 340.)
        .clamp(0., 1.35)
}
