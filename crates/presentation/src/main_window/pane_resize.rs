use super::{Message, appearance};
use iced::{
    Color, Element, Event, Length, Point, Rectangle, Renderer, Size, Theme,
    advanced::{
        Clipboard, Layout, Shell, Widget, layout, mouse,
        renderer::{self, Renderer as _},
        widget::{Tree, tree},
    },
    border, window,
};

#[derive(Clone, Copy, Debug)]
pub(super) enum Side {
    Channels,
    Members,
}

pub(super) const THICKNESS: f32 = 5.0;

pub(super) fn sidebar(side: Side) -> Element<'static, Message> {
    Element::new(Divider::Sidebar(side))
}

pub(super) fn call_stage() -> Element<'static, Message> {
    Element::new(Divider::CallStage)
}

enum Divider {
    Sidebar(Side),
    CallStage,
}

#[derive(Default)]
struct State {
    drag: Option<Drag>,
    hovered: bool,
}

struct Drag {
    applied: f32,
    latest: f32,
}

impl Divider {
    fn coordinate(&self, position: Point) -> f32 {
        match self {
            Self::Sidebar(_) => position.x.round(),
            Self::CallStage => position.y,
        }
    }

    fn apply_drag(&self, drag: &mut Drag, shell: &mut Shell<'_, Message>) {
        let delta = drag.latest - drag.applied;
        drag.applied = drag.latest;
        if delta.is_finite() && delta != 0.0 {
            shell.publish(match self {
                Self::Sidebar(side) => Message::ResizeSidebar(*side, delta),
                Self::CallStage => Message::CallStageResize(delta),
            });
        }
    }
}

impl Widget<Message, Theme, Renderer> for Divider {
    fn size(&self) -> Size<Length> {
        match self {
            Self::Sidebar(_) => Size::new(THICKNESS.into(), Length::Fill),
            Self::CallStage => Size::new(Length::Fill, THICKNESS.into()),
        }
    }

    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn layout(&mut self, _: &mut Tree, _: &Renderer, limits: &layout::Limits) -> layout::Node {
        let size = self.size();
        layout::atomic(limits, size.width, size.height)
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _: &Renderer,
        _: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        _: &Rectangle,
    ) {
        let state = tree.state.downcast_mut::<State>();
        let bounds = layout.bounds();
        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                if let Some(position) = cursor.position_over(bounds) {
                    let position = self.coordinate(position);
                    state.drag = Some(Drag {
                        applied: position,
                        latest: position,
                    });
                    shell.request_redraw();
                    shell.capture_event();
                }
            }
            Event::Mouse(mouse::Event::CursorMoved { position }) => {
                let hovered = bounds.contains(*position);
                if state.hovered != hovered {
                    state.hovered = hovered;
                    shell.request_redraw();
                }
                if let Some(drag) = &mut state.drag {
                    drag.latest = self.coordinate(*position);
                    if drag.applied != drag.latest {
                        shell.request_redraw();
                    }
                    shell.capture_event();
                }
            }
            Event::Window(window::Event::RedrawRequested(_)) => {
                if let Some(drag) = &mut state.drag {
                    self.apply_drag(drag, shell);
                }
            }
            Event::Mouse(
                mouse::Event::ButtonReleased(mouse::Button::Left) | mouse::Event::CursorLeft,
            )
            | Event::Window(window::Event::Unfocused) => {
                let hovered = matches!(event, Event::Mouse(mouse::Event::ButtonReleased(_)))
                    && cursor.is_over(bounds);
                if state.hovered != hovered {
                    state.hovered = hovered;
                    shell.request_redraw();
                }
                if let Some(mut drag) = state.drag.take() {
                    self.apply_drag(&mut drag, shell);
                    if matches!(self, Self::Sidebar(_)) {
                        shell.publish(Message::SaveSidebar);
                    }
                    shell.request_redraw();
                    shell.capture_event();
                }
            }
            _ => {}
        }
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        _: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        if bounds.intersection(viewport).is_none() {
            return;
        }
        let active = tree.state.downcast_ref::<State>().drag.is_some() || cursor.is_over(bounds);
        let primary = theme.palette().primary;
        let separator = appearance::divider(theme);
        let fill = |renderer: &mut Renderer, bounds, color: Color, radius| {
            renderer.fill_quad(
                renderer::Quad {
                    bounds,
                    border: border::rounded(radius),
                    ..Default::default()
                },
                color,
            );
        };
        let line_offset = (THICKNESS - 1.0) * 0.5;
        match self {
            Self::Sidebar(_) => fill(
                renderer,
                Rectangle::new(
                    Point::new(bounds.x + line_offset, bounds.y),
                    Size::new(1.0, bounds.height),
                ),
                if active { primary } else { separator },
                0.0,
            ),
            Self::CallStage => {
                fill(
                    renderer,
                    Rectangle::new(
                        Point::new(bounds.x, bounds.y + line_offset),
                        Size::new(bounds.width, 1.0),
                    ),
                    separator,
                    0.0,
                );
                let handle_width = bounds.width.min(30.0);
                fill(
                    renderer,
                    Rectangle::new(
                        Point::new(
                            bounds.x + (bounds.width - handle_width) * 0.5,
                            bounds.y + 1.0,
                        ),
                        Size::new(handle_width, 3.0),
                    ),
                    if active {
                        primary
                    } else {
                        appearance::MUTED.scale_alpha(0.42)
                    },
                    1.5,
                );
            }
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _: &Rectangle,
        _: &Renderer,
    ) -> mouse::Interaction {
        if tree.state.downcast_ref::<State>().drag.is_some() || cursor.is_over(layout.bounds()) {
            return match self {
                Self::Sidebar(_) => mouse::Interaction::ResizingHorizontally,
                Self::CallStage => mouse::Interaction::ResizingRow,
            };
        }
        mouse::Interaction::default()
    }
}

#[cfg(all(test, windows))]
mod tests;
