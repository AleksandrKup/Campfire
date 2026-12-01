//! Report the actual Iced player rectangle to the native child after layout and DPI changes.
use super::Action;
use campfire_application::chat::web::PlayerBounds;
use iced::{
    Element, Length, Rectangle, Renderer, Theme, mouse,
    widget::{self, canvas},
    window,
};

pub(super) fn surface<'a>(generation: u64, scale: f32) -> Element<'a, Action> {
    canvas::Canvas::new(Surface { generation, scale })
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

struct Surface {
    generation: u64,
    scale: f32,
}

impl canvas::Program<Action> for Surface {
    type State = Option<(u64, PlayerBounds)>;
    fn update(
        &self,
        previous: &mut Self::State,
        event: &canvas::Event,
        bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Option<widget::Action<Action>> {
        if !matches!(
            event,
            canvas::Event::Window(window::Event::RedrawRequested(_))
        ) {
            return None;
        }
        let bounds = PlayerBounds {
            x: (bounds.x * self.scale).round() as i32,
            y: (bounds.y * self.scale).round() as i32,
            width: (bounds.width * self.scale).round().max(1.0) as u32,
            height: (bounds.height * self.scale).round().max(1.0) as u32,
        };
        let placement = (self.generation, bounds);
        if *previous == Some(placement) {
            return None;
        }
        *previous = Some(placement);
        Some(widget::Action::publish(Action::Place(
            self.generation,
            bounds,
        )))
    }
    fn draw(
        &self,
        _: &Self::State,
        _: &Renderer,
        _: &Theme,
        _: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        Vec::new()
    }
}
