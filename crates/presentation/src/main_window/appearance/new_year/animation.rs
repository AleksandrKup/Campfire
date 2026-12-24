//! The garland drives the room and connection pages. The welcome page already
//! has a clock for its fire. Neither case publishes messages for the ornaments.

use super::{GOLD, Rgb, SNOW, bulbs};
use iced::{
    Color, Element, Event, Length, Point, Rectangle, Renderer, Theme, mouse,
    widget::{
        canvas::{self, Frame, Path},
        stack,
    },
    window,
};
use std::time::{Duration, Instant};

const STEP_MS: u64 = 50;
pub(super) const TREE_LIGHTS: [(f32, f32); 5] =
    [(26., 69.), (42., 89.), (22., 92.), (16., 110.), (49., 114.)];

pub(super) fn frame_number(start: Instant, now: Instant) -> u64 {
    now.saturating_duration_since(start).as_millis() as u64 / STEP_MS
}

pub(super) fn seconds(frame: u64) -> f32 {
    (frame * STEP_MS) as f32 / 1000.
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Scene {
    Lights { schedule_redraw: bool },
    Clearing,
    Spruce,
}

impl Scene {
    pub(super) fn decorate<'a, Message: 'a>(
        self,
        background: Element<'a, Message>,
        clock: impl Into<super::Clock>,
    ) -> Element<'a, Message> {
        let clock = clock.into();
        let Some(start) = clock.start else {
            return background;
        };
        stack![
            background,
            canvas::Canvas::new(Animation {
                scene: self,
                start,
                #[cfg(windows)]
                target: clock.target
            })
            .width(Length::Fill)
            .height(Length::Fill)
        ]
        .into()
    }

    fn paint(self, frame: &mut Frame, seconds: f32) {
        match self {
            Self::Lights { .. } => {
                for (index, (left, top, color)) in bulbs().enumerate() {
                    let bulb = Point::new(frame.width() * left / 240., top);
                    let wave = 0.5 + 0.5 * (seconds * 2.4 - index as f32 * 0.74).cos();
                    // Soft troughs keep the entire strand visible between crests.
                    dot(frame, bulb, 3.8, [9, 29, 33], (1. - wave) * 0.64);
                    shine(frame, bulb, color, 3.4, wave * wave);
                }
            }
            Self::Clearing => {
                snowfall(frame, seconds, 38);
                for (left, top, phase) in [(52., 19., 0.), (230., 23., 2.4)] {
                    shine(
                        frame,
                        Point::new(left, top),
                        GOLD,
                        8.,
                        0.55 + 0.45 * (seconds * 2. + phase).sin(),
                    );
                }
            }
            Self::Spruce => {
                snowfall(frame, seconds, 17);
                shine(
                    frame,
                    Point::new(32., 41.),
                    GOLD,
                    9.,
                    0.6 + 0.4 * (seconds * 2.).cos(),
                );
                for (index, (left, top)) in TREE_LIGHTS.into_iter().enumerate() {
                    let intensity = 0.5 + 0.5 * (seconds * 2.7 + index as f32 * 1.63).sin();
                    shine(
                        frame,
                        Point::new(left, top),
                        super::LIGHTS[index % 4],
                        4.,
                        intensity,
                    );
                }
            }
        }
    }
}

struct Animation {
    scene: Scene,
    start: Instant,
    #[cfg(windows)]
    target: Option<super::super::motion::Target>,
}

#[derive(Default)]
struct State {
    frame: u64,
    geometry: canvas::Cache,
    #[cfg(windows)]
    layer: super::super::motion::Layer<Scene>,
}

impl<Message> canvas::Program<Message> for Animation {
    type State = State;

    fn update(
        &self,
        state: &mut State,
        event: &Event,
        _bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Option<canvas::Action<Message>> {
        let Event::Window(window::Event::RedrawRequested(now)) = event else {
            return None;
        };
        #[cfg(windows)]
        if state
            .layer
            .update(self.target.as_ref(), self.scene, _bounds, *now, || {
                super::motion::lights(
                    self.scene,
                    _bounds.size(),
                    now.saturating_duration_since(self.start).as_secs_f32(),
                )
            })
        {
            return None;
        }
        let frame = frame_number(self.start, *now);
        if state.frame != frame {
            state.frame = frame;
            state.geometry.clear();
        }
        let drive = matches!(
            self.scene,
            Scene::Lights {
                schedule_redraw: true
            }
        );
        #[cfg(windows)]
        let drive = drive || self.target.is_some();
        drive.then(|| {
            canvas::Action::request_redraw_at(
                self.start + Duration::from_millis((frame + 1) * STEP_MS),
            )
        })
    }

    fn draw(
        &self,
        state: &State,
        renderer: &Renderer,
        _: &Theme,
        bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        #[cfg(windows)]
        if state.layer.active() {
            return vec![];
        }
        let seconds = seconds(state.frame);
        vec![state.geometry.draw(renderer, bounds.size(), |frame| {
            self.scene.paint(frame, seconds)
        })]
    }
}

pub(super) fn dot(
    frame: &mut Frame,
    center: Point,
    radius: f32,
    [red, green, blue]: Rgb,
    opacity: f32,
) {
    frame.fill(
        &Path::circle(center, radius),
        Color::from_rgba8(red, green, blue, opacity),
    );
}

pub(super) fn shine(frame: &mut Frame, center: Point, color: Rgb, radius: f32, intensity: f32) {
    for (size, opacity) in [(1.62, 0.026), (1.23, 0.055), (0.89, 0.12), (0.52, 0.28)] {
        dot(frame, center, radius * size, color, intensity * opacity);
    }
    let length = radius * (0.45 + intensity * 0.8);
    let sparkle = Path::new(|path| {
        for (index, (horizontal, vertical)) in [
            (0., -1.),
            (0.15, -0.15),
            (0.76, 0.),
            (0.15, 0.15),
            (0., 1.),
            (-0.15, 0.15),
            (-0.76, 0.),
            (-0.15, -0.15),
        ]
        .into_iter()
        .enumerate()
        {
            let point = Point::new(center.x + length * horizontal, center.y + length * vertical);
            if index == 0 {
                path.move_to(point);
            } else {
                path.line_to(point);
            }
        }
        path.close();
    });
    frame.fill(&sparkle, Color::from_rgba8(255, 251, 216, intensity));
}

fn snowfall(frame: &mut Frame, seconds: f32, count: usize) {
    // Each flake follows a deterministic path. Fade at the top and bottom
    // so the loop never pops, even after an idle or skipped frame.
    for index in 0..count {
        let seed = index as f32;
        let depth = (seed * 0.618).fract();
        let progress = (seed * 0.381 + seconds * (0.075 + depth * 0.12)).fract();
        let left = frame.width() * (seed * 0.7549 + 0.24).fract()
            + (seconds * 0.82 + seed * 1.83).sin() * (3. + depth * 5.);
        let top = progress * frame.height();
        let opacity = (progress * std::f32::consts::PI).sin() * (0.32 + depth * 0.52);
        dot(
            frame,
            Point::new(left, top),
            0.55 + depth * 0.95,
            SNOW,
            opacity,
        );
    }
}
