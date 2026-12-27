//! Cursor-anchored context panels and their exact activation/dismissal events.
use iced::{
    Element, Event, Length, Point, Rectangle, Size, Theme,
    advanced::{Layout, Widget, layout, renderer, widget::Tree},
    keyboard, mouse,
};
use std::{cell::Cell, rc::Rc};

const WINDOW_MARGIN: f32 = 8.0;

enum Behavior<'a, Message> {
    WindowPointer(Box<dyn Fn(Message, Point) -> Message + 'a>),
    BehindModal,
    Position(Point),
    Dismiss(Box<dyn Fn() -> Message + 'a>),
    Trigger(mouse::Button, Box<dyn Fn(Point) -> Message + 'a>),
    ButtonAnchor(Rc<Cell<Point>>),
}

struct Panel<'a, Message, Renderer> {
    content: Element<'a, Message, Theme, Renderer>,
    behavior: Behavior<'a, Message>,
}

/// Resolve menu anchors at the window boundary, before scrollable widgets add
/// their content offsets to the cursor passed to their children.
pub(super) fn window_input<'a, Message: 'a>(
    content: Element<'a, Message>,
    behind_modal: bool,
    remap: impl Fn(Message, Point) -> Message + 'a,
) -> Element<'a, Message> {
    Element::new(Panel {
        content,
        behavior: if behind_modal {
            Behavior::BehindModal
        } else {
            Behavior::WindowPointer(Box::new(remap))
        },
    })
}

pub(crate) fn positioned<'a, Message: 'a>(
    content: Element<'a, Message>,
    anchor: Point,
) -> Element<'a, Message> {
    Element::new(Panel {
        content,
        behavior: Behavior::Position(anchor),
    })
}

pub(super) fn dismiss_outside<'a, Message: Clone + 'a>(
    content: Element<'a, Message>,
    dismiss: Message,
) -> Element<'a, Message> {
    Element::new(Panel {
        content,
        behavior: Behavior::Dismiss(Box::new(move || dismiss.clone())),
    })
}

pub(super) fn trigger<'a, Message: 'a>(
    content: Element<'a, Message>,
    button: mouse::Button,
    open: impl Fn(Point) -> Message + 'a,
) -> Element<'a, Message> {
    Element::new(Panel {
        content,
        behavior: Behavior::Trigger(button, Box::new(open)),
    })
}

pub(super) fn button_anchor<'a, Message: 'a>(
    content: Element<'a, ()>,
    open: impl Fn(Point) -> Message + 'a,
) -> Element<'a, Message> {
    let position = Rc::new(Cell::new(Point::ORIGIN));
    let activation = position.clone();
    Element::new(Panel {
        content: content.map(move |()| open(activation.get())),
        behavior: Behavior::ButtonAnchor(position),
    })
}

fn clamped_origin(anchor: Point, panel: Size, viewport: Size) -> Point {
    let margin_x = WINDOW_MARGIN.min(viewport.width * 0.5);
    let margin_y = WINDOW_MARGIN.min(viewport.height * 0.5);
    let coordinate = |value: f32, extent: f32, available: f32, margin: f32| {
        let value = if value.is_finite() { value } else { margin };
        value.clamp(margin, (available - extent - margin).max(margin))
    };
    Point::new(
        coordinate(anchor.x, panel.width, viewport.width, margin_x),
        coordinate(anchor.y, panel.height, viewport.height, margin_y),
    )
}

impl<Message, Renderer: iced::advanced::Renderer> Widget<Message, Theme, Renderer>
    for Panel<'_, Message, Renderer>
{
    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(self.content.as_widget())]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn size(&self) -> Size<Length> {
        if matches!(self.behavior, Behavior::Position(_)) {
            Size::new(Length::Fill, Length::Fill)
        } else {
            self.content.as_widget().size()
        }
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        if let Behavior::Position(anchor) = self.behavior {
            let size = limits.max();
            let available = Size::new(
                (size.width - 2.0 * WINDOW_MARGIN).max(0.0),
                (size.height - 2.0 * WINDOW_MARGIN).max(0.0),
            );
            let child = self.content.as_widget_mut().layout(
                &mut tree.children[0],
                renderer,
                &layout::Limits::new(Size::ZERO, available),
            );
            let position = clamped_origin(anchor, child.size(), size);
            layout::Node::with_children(size, vec![child.move_to(position)])
        } else {
            let child =
                self.content
                    .as_widget_mut()
                    .layout(&mut tree.children[0], renderer, limits);
            layout::Node::with_children(child.size(), vec![child])
        }
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn iced::advanced::widget::Operation,
    ) {
        self.content.as_widget_mut().operate(
            &mut tree.children[0],
            layout.children().next().unwrap(),
            renderer,
            operation,
        );
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn iced::advanced::Clipboard,
        shell: &mut iced::advanced::Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        // Keep the focused editor and scroll position intact. Opaque alone
        // does not prevent keyboard, IME or wheel input reaching the back layer.
        if matches!(self.behavior, Behavior::BehindModal) && !matches!(event, Event::Window(_)) {
            if !matches!(
                event,
                Event::Keyboard(keyboard::Event::KeyPressed {
                    key: keyboard::Key::Named(keyboard::key::Named::Escape),
                    ..
                })
            ) {
                shell.capture_event();
            }
            // Escape is routed by the window subscription to CancelExit.
            return;
        }
        if let Behavior::WindowPointer(remap) = &self.behavior
            && matches!(
                event,
                Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right))
            )
            && let Some(position) = cursor.position()
        {
            let mut messages = Vec::new();
            let mut child_shell = iced::advanced::Shell::new(&mut messages);
            if shell.is_event_captured() {
                child_shell.capture_event();
            }
            self.content.as_widget_mut().update(
                &mut tree.children[0],
                event,
                layout.children().next().unwrap(),
                cursor,
                renderer,
                clipboard,
                &mut child_shell,
                viewport,
            );
            // Use this event's actual position; caching CursorMoved or a scroll
            // offset would be stale after wheel scrolling in the same event batch.
            shell.merge(child_shell, |message| remap(message, position));
            return;
        }
        let pointer = match event {
            Event::Touch(
                iced::touch::Event::FingerPressed { position, .. }
                | iced::touch::Event::FingerMoved { position, .. }
                | iced::touch::Event::FingerLifted { position, .. }
                | iced::touch::Event::FingerLost { position, .. },
            ) => Some(*position),
            _ => cursor.position(),
        };
        let inside = pointer.is_some_and(|position| layout.bounds().contains(position));
        match &self.behavior {
            Behavior::Dismiss(dismiss) => {
                if matches!(
                    event,
                    Event::Keyboard(keyboard::Event::KeyPressed {
                        key: keyboard::Key::Named(keyboard::key::Named::Escape),
                        ..
                    })
                ) {
                    shell.publish(dismiss());
                    shell.capture_event();
                    return;
                }
                if let Event::Mouse(mouse::Event::ButtonPressed(button)) = event
                    && !inside
                {
                    shell.publish(dismiss());
                    // A right click can immediately open another tile's menu.
                    // Other clicks only close this panel, without click-through.
                    if *button != mouse::Button::Right {
                        shell.capture_event();
                    }
                    return;
                }
                if matches!(
                    event,
                    Event::Touch(iced::touch::Event::FingerPressed { .. })
                ) && !inside
                {
                    shell.publish(dismiss());
                    shell.capture_event();
                    return;
                }
            }
            Behavior::Trigger(button, open) => {
                if let Event::Mouse(mouse::Event::ButtonPressed(pressed)) = event
                    && pressed == button
                    && cursor.is_over(layout.bounds())
                {
                    let bounds = layout.bounds();
                    let anchor = if *button == mouse::Button::Right {
                        cursor.position().unwrap_or(bounds.position())
                    } else {
                        // Ellipsis opens just below its button even without a
                        // previously tracked pointer position.
                        Point::new(bounds.x, bounds.y + bounds.height)
                    };
                    shell.publish(open(anchor));
                    shell.capture_event();
                    return;
                }
            }
            Behavior::Position(_) | Behavior::WindowPointer(_) | Behavior::BehindModal => {}
            Behavior::ButtonAnchor(position) => {
                let bounds = layout.bounds();
                position.set(Point::new(bounds.x, bounds.y + bounds.height));
            }
        }
        self.content.as_widget_mut().update(
            &mut tree.children[0],
            event,
            layout.children().next().unwrap(),
            cursor,
            renderer,
            clipboard,
            shell,
            viewport,
        );
        if matches!(self.behavior, Behavior::Dismiss(_))
            && matches!(
                event,
                Event::Mouse(
                    mouse::Event::ButtonPressed(_)
                        | mouse::Event::ButtonReleased(_)
                        | mouse::Event::WheelScrolled { .. }
                ) | Event::Touch(_)
            )
            && inside
        {
            shell.capture_event();
        }
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        self.content.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            layout.children().next().unwrap(),
            cursor,
            viewport,
        );
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        let content = layout.children().next().unwrap();
        if matches!(self.behavior, Behavior::BehindModal) || !cursor.is_over(content.bounds()) {
            return mouse::Interaction::None;
        }
        let interaction = self.content.as_widget().mouse_interaction(
            &tree.children[0],
            content,
            cursor,
            viewport,
            renderer,
        );
        if interaction == mouse::Interaction::None && matches!(self.behavior, Behavior::Dismiss(_))
        {
            mouse::Interaction::Idle
        } else {
            interaction
        }
    }

    fn overlay<'a>(
        &'a mut self,
        tree: &'a mut Tree,
        layout: Layout<'a>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: iced::Vector,
    ) -> Option<iced::advanced::overlay::Element<'a, Message, Theme, Renderer>> {
        if matches!(self.behavior, Behavior::BehindModal) {
            return None;
        }
        self.content.as_widget_mut().overlay(
            &mut tree.children[0],
            layout.children().next().unwrap(),
            renderer,
            viewport,
            translation,
        )
    }
}

#[cfg(test)]
mod tests;
