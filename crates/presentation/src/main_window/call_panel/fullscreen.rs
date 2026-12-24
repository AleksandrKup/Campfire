//! Observe input inside the fullscreen call, without rebuilding the room on
//! each pointer sample. The dock occupies the same space when hidden.
use super::Message;
use iced::{
    Element, Event, Length, Padding, Rectangle, Renderer, Theme, mouse,
    widget::{canvas, container, space, stack},
    window,
};
use std::time::{Duration, Instant};

const IDLE: Duration = Duration::from_millis(2500);

pub(super) fn dock<'a>(
    visible: bool,
    modal: bool,
    content: impl FnOnce() -> Element<'a, Message>,
) -> Element<'a, Message> {
    let bar: Element<'a, Message> = if visible || modal {
        container(content())
            .center_x(Length::Fill)
            .padding(Padding::from([0.0, 12.0]).top(6.0))
            .into()
    } else {
        space().width(Length::Fill).height(54).into()
    };
    stack![
        bar,
        canvas::Canvas::new(Activity { visible, modal })
            .width(Length::Fill)
            .height(Length::Fill),
    ]
    .width(Length::Fill)
    .height(54)
    .into()
}

struct Activity {
    visible: bool,
    modal: bool,
}

impl canvas::Program<Message> for Activity {
    type State = Option<Instant>;

    fn update(
        &self,
        deadline: &mut Self::State,
        event: &Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<canvas::Action<Message>> {
        if self.modal {
            *deadline = None;
            return None;
        }
        let over_dock = cursor.is_over(bounds);
        match event {
            Event::Mouse(
                mouse::Event::CursorMoved { .. }
                | mouse::Event::ButtonPressed(_)
                | mouse::Event::ButtonReleased(_)
                | mouse::Event::WheelScrolled { .. },
            )
            | Event::Keyboard(iced::keyboard::Event::KeyPressed { .. }) => {
                let previous = *deadline;
                *deadline = (!over_dock).then(|| Instant::now() + IDLE);
                if !self.visible {
                    return Some(canvas::Action::publish(Message::CallToolbarVisible(true)));
                }
                // An earlier wake already covers later pointer samples.
                if previous.is_none() {
                    return deadline.map(canvas::Action::request_redraw_at);
                }
            }
            Event::Mouse(mouse::Event::CursorLeft) if self.visible && deadline.is_none() => {
                // The pointer can leave the window directly from the dock
                // onto another monitor, without crossing the video again.
                let until = Instant::now() + IDLE;
                *deadline = Some(until);
                return Some(canvas::Action::request_redraw_at(until));
            }
            Event::Window(window::Event::RedrawRequested(now)) if self.visible => {
                if over_dock {
                    *deadline = None;
                    return None;
                }
                let until = *deadline.get_or_insert(*now + IDLE);
                if *now >= until {
                    *deadline = None;
                    return Some(canvas::Action::publish(Message::CallToolbarVisible(false)));
                }
                return Some(canvas::Action::request_redraw_at(until));
            }
            _ => {}
        }
        None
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

#[cfg(test)]
mod tests {
    use super::*;
    use iced::{Point, Size, widget::canvas::Program};

    #[test]
    fn fullscreen_mouse_motion_only_publishes_visibility_changes() {
        let bounds = Rectangle::new(Point::new(0., 1012.), Size::new(1920., 54.));
        let tile = Point::new(1120., 975.);
        let button = Point::new(1133., 1041.);
        let mut deadline = None;
        let mut dock = Activity {
            visible: false,
            modal: false,
        };
        let moved = |position| Event::Mouse(mouse::Event::CursorMoved { position });
        let redraw = |time| Event::Window(window::Event::RedrawRequested(time));
        let send = |activity: &Activity, deadline: &mut Option<Instant>, event, position| {
            activity
                .update(deadline, &event, bounds, mouse::Cursor::Available(position))
                .and_then(|action| {
                    let (message, _, status) = action.into_inner();
                    assert_eq!(status, iced::event::Status::Ignored);
                    message
                })
        };
        assert!(matches!(
            send(&dock, &mut deadline, moved(tile), tile),
            Some(Message::CallToolbarVisible(true))
        ));
        dock.visible = true;
        for position in [tile, button, tile, button].into_iter().cycle().take(1000) {
            assert!(send(&dock, &mut deadline, moved(position), position).is_none());
        }
        assert!(send(&dock, &mut deadline, redraw(Instant::now() + IDLE), button).is_none());
        assert!(deadline.is_none());
        let leaving = dock
            .update(
                &mut deadline,
                &Event::Mouse(mouse::Event::CursorLeft),
                bounds,
                mouse::Cursor::Unavailable,
            )
            .unwrap()
            .into_inner();
        assert_eq!(leaving.1, window::RedrawRequest::At(deadline.unwrap()));
        assert!(send(&dock, &mut deadline, moved(tile), tile).is_none());
        let expiry = deadline.unwrap();
        assert!(
            send(
                &dock,
                &mut deadline,
                redraw(expiry - Duration::from_millis(1)),
                tile
            )
            .is_none()
        );
        assert!(matches!(
            send(&dock, &mut deadline, redraw(expiry), tile),
            Some(Message::CallToolbarVisible(false))
        ));
        assert!(deadline.is_none());
    }
}
