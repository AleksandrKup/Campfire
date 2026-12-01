use super::Message;
use iced::{
    Color, Element, Event, Length, Point, Rectangle, Renderer, Size, Task, Theme, Vector,
    advanced::{
        Clipboard, Layout, Shell, Widget, layout, mouse, overlay, renderer,
        renderer::Renderer as _,
        widget::{
            Id, Operation, Tree, operate,
            operation::{Focusable, Outcome},
            tree,
        },
    },
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Panel {
    Rooms,
    Channels,
    Content,
    Members,
}

impl Panel {
    const ORDER: [Self; 4] = [Self::Rooms, Self::Channels, Self::Content, Self::Members];

    fn id(self) -> Id {
        Id::new(match self {
            Self::Rooms => "panel-focus-rooms",
            Self::Channels => "panel-focus-channels",
            Self::Content => "panel-focus-content",
            Self::Members => "panel-focus-members",
        })
    }

    pub(super) fn wrap<'a>(self, body: impl Into<Element<'a, Message>>) -> Element<'a, Message> {
        Element::new(Frame {
            panel: self,
            body: body.into(),
        })
    }
}

#[derive(Default)]
struct Anchor(bool);

impl Focusable for Anchor {
    fn is_focused(&self) -> bool {
        self.0
    }
    fn focus(&mut self) {
        self.0 = true;
    }
    fn unfocus(&mut self) {
        self.0 = false;
    }
}

struct Frame<'a> {
    panel: Panel,
    body: Element<'a, Message>,
}

impl Widget<Message, Theme, Renderer> for Frame<'_> {
    fn size(&self) -> Size<Length> {
        self.body.as_widget().size()
    }
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Anchor>()
    }
    fn state(&self) -> tree::State {
        tree::State::new(Anchor::default())
    }
    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.body)]
    }
    fn diff(&self, tree: &mut Tree) {
        tree.children[0].diff(&self.body);
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.body
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        op: &mut dyn Operation,
    ) {
        let id = self.panel.id();
        op.container(Some(&id), layout.bounds());
        op.focusable(
            Some(&id),
            layout.bounds(),
            tree.state.downcast_mut::<Anchor>(),
        );
        op.traverse(&mut |op| {
            self.body
                .as_widget_mut()
                .operate(&mut tree.children[0], layout, renderer, op)
        });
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
        self.body.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            layout,
            cursor,
            viewport,
        );
        if tree.state.downcast_ref::<Anchor>().is_focused() {
            renderer.fill_quad(
                renderer::Quad {
                    bounds: layout.bounds(),
                    border: iced::Border::default()
                        .color(theme.palette().primary)
                        .width(2),
                    ..Default::default()
                },
                Color::TRANSPARENT,
            );
        }
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        if matches!(event, Event::Mouse(mouse::Event::ButtonPressed(_))) {
            tree.state.downcast_mut::<Anchor>().unfocus();
        }
        self.body.as_widget_mut().update(
            &mut tree.children[0],
            event,
            layout,
            cursor,
            renderer,
            clipboard,
            shell,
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
        self.body.as_widget().mouse_interaction(
            &tree.children[0],
            layout,
            cursor,
            viewport,
            renderer,
        )
    }

    fn overlay<'a>(
        &'a mut self,
        tree: &'a mut Tree,
        layout: Layout<'a>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'a, Message, Theme, Renderer>> {
        self.body.as_widget_mut().overlay(
            &mut tree.children[0],
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}

#[derive(Default)]
struct Visible {
    bounds: [Option<Rectangle>; 4],
    focused: Option<Point>,
}

impl Operation<Visible> for Visible {
    fn traverse(&mut self, descend: &mut dyn FnMut(&mut dyn Operation<Visible>)) {
        descend(self);
    }

    fn container(&mut self, id: Option<&Id>, bounds: Rectangle) {
        if let Some(position) = Panel::ORDER
            .iter()
            .position(|panel| id == Some(&panel.id()))
        {
            self.bounds[position] = Some(bounds);
        }
    }

    fn focusable(&mut self, _: Option<&Id>, bounds: Rectangle, focus: &mut dyn Focusable) {
        if focus.is_focused() {
            self.focused = Some(bounds.center());
        }
    }

    fn finish(&self) -> Outcome<Visible> {
        Outcome::Some(Visible {
            bounds: self.bounds,
            focused: self.focused,
        })
    }
}

impl Visible {
    fn next(self, reverse: bool) -> Option<Panel> {
        let visible: Vec<_> = Panel::ORDER
            .into_iter()
            .zip(self.bounds)
            .filter_map(|(panel, bounds)| bounds.map(|bounds| (panel, bounds)))
            .collect();
        let count = visible.len();
        if count == 0 {
            return None;
        }
        let current = self.focused.and_then(|point| {
            visible
                .iter()
                .position(|(_, bounds)| bounds.contains(point))
        });
        let index = match (current, reverse) {
            (Some(index), true) => (index + count - 1) % count,
            (Some(index), false) => (index + 1) % count,
            (None, true) => count - 1,
            (None, false) => 0,
        };
        Some(visible[index].0)
    }
}

pub(super) fn cycle(reverse: bool) -> Task<Message> {
    operate(Visible::default()).then(move |visible| {
        visible.next(reverse).map_or_else(Task::none, |panel| {
            iced::widget::operation::focus(panel.id())
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn traversal_wraps_and_skips_a_hidden_panel() {
        let bounds = [
            Some(Rectangle::new(Point::ORIGIN, Size::new(56.0, 400.0))),
            None,
            Some(Rectangle::new(
                Point::new(56.0, 0.0),
                Size::new(600.0, 400.0),
            )),
            Some(Rectangle::new(
                Point::new(656.0, 0.0),
                Size::new(200.0, 400.0),
            )),
        ];
        let next = |focused, reverse| Visible { bounds, focused }.next(reverse);
        assert_eq!(next(None, false), Some(Panel::Rooms));
        assert_eq!(next(None, true), Some(Panel::Members));
        assert_eq!(
            next(Some(Point::new(20.0, 200.0)), false),
            Some(Panel::Content)
        );
        assert_eq!(
            next(Some(Point::new(700.0, 200.0)), false),
            Some(Panel::Rooms)
        );
        assert_eq!(
            next(Some(Point::new(400.0, 200.0)), true),
            Some(Panel::Rooms)
        );
    }
}
