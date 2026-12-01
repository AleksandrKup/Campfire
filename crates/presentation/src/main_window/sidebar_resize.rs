use super::{Message, appearance};
use iced::{
    Element, Length, Point, Rectangle, Renderer, Size, Theme, mouse, widget::canvas, window,
};

#[derive(Clone, Copy, Debug)]
pub(super) enum Side {
    Channels,
    Members,
}

pub(super) const WIDTH: f32 = 5.0;

pub(super) fn divider(side: Side) -> Element<'static, Message> {
    canvas::Canvas::new(Divider(side))
        .width(WIDTH)
        .height(Length::Fill)
        .into()
}

struct Divider(Side);

impl canvas::Program<Message> for Divider {
    type State = Option<f32>;

    fn update(
        &self,
        previous: &mut Self::State,
        event: &canvas::Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<canvas::Action<Message>> {
        match event {
            canvas::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left))
                if cursor.is_over(bounds) =>
            {
                *previous = cursor.position().map(|point| point.x);
                Some(canvas::Action::capture())
            }
            canvas::Event::Mouse(mouse::Event::CursorMoved { position }) if previous.is_some() => {
                let delta = position.x - previous.replace(position.x)?;
                Some(canvas::Action::publish(Message::ResizeSidebar(self.0, delta)).and_capture())
            }
            canvas::Event::Mouse(
                mouse::Event::ButtonReleased(mouse::Button::Left) | mouse::Event::CursorLeft,
            )
            | canvas::Event::Window(window::Event::Unfocused) => previous
                .take()
                .map(|_| canvas::Action::publish(Message::SaveSidebar).and_capture()),
            _ => None,
        }
    }

    fn draw(
        &self,
        state: &Self::State,
        renderer: &Renderer,
        theme: &Theme,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let color = if state.is_some() || cursor.is_over(bounds) {
            theme.palette().primary
        } else {
            appearance::divider(theme)
        };
        frame.fill_rectangle(
            Point::new((WIDTH - 1.0) / 2.0, 0.0),
            Size::new(1.0, bounds.height),
            color,
        );
        vec![frame.into_geometry()]
    }

    fn mouse_interaction(
        &self,
        state: &Self::State,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> mouse::Interaction {
        if state.is_some() || cursor.is_over(bounds) {
            mouse::Interaction::ResizingHorizontally
        } else {
            mouse::Interaction::default()
        }
    }
}
