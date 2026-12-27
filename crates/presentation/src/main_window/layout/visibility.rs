//! Keep the widget tree while the OS hides this window. A fresh Element is
//! built from the latest state on restore, with the original edit and scroll state.
use iced::{
    Element, Event, Length, Rectangle, Renderer, Size, Theme, Vector,
    advanced::{
        Clipboard, Layout, Shell, Widget, layout, overlay, renderer,
        widget::{Operation, Tree, tree},
    },
    mouse,
};

pub(super) fn view<'a, Message: 'a>(
    hidden: bool,
    content: impl FnOnce() -> Element<'a, Message>,
) -> Element<'a, Message> {
    Element::new(Window((!hidden).then(content)))
}

struct Window<'a, Message>(Option<Element<'a, Message>>);
struct Visible(bool);

impl<Message> Widget<Message, Theme, Renderer> for Window<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Visible>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(Visible(self.0.is_some()))
    }

    fn children(&self) -> Vec<Tree> {
        self.0.iter().map(Tree::new).collect()
    }

    fn diff(&self, tree: &mut Tree) {
        let visible = &mut tree.state.downcast_mut::<Visible>().0;
        if let Some(content) = &self.0 {
            *visible = true;
            tree.diff_children(std::slice::from_ref(content));
        } else if std::mem::take(visible) {
            // Walk once on the transition, never on subsequent background events.
            crate::live_video::release_window_tiles(tree);
        }
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fill)
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        match &mut self.0 {
            Some(child) => child
                .as_widget_mut()
                .layout(&mut tree.children[0], renderer, limits),
            None => layout::atomic(limits, Length::Fill, Length::Fill),
        }
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        if let Some(child) = &mut self.0 {
            child
                .as_widget_mut()
                .operate(&mut tree.children[0], layout, renderer, operation);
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
        if let Some(child) = &mut self.0 {
            child.as_widget_mut().update(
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
        if let Some(child) = &self.0 {
            child.as_widget().draw(
                &tree.children[0],
                renderer,
                theme,
                style,
                layout,
                cursor,
                viewport,
            );
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        self.0.as_ref().map_or(mouse::Interaction::None, |child| {
            child.as_widget().mouse_interaction(
                &tree.children[0],
                layout,
                cursor,
                viewport,
                renderer,
            )
        })
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        self.0.as_mut()?.as_widget_mut().overlay(
            &mut tree.children[0],
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}

#[test]
fn hidden_windows_skip_content_and_restore_scroll_and_input_focus() {
    use iced::{
        Font,
        advanced::widget::operation::{Focusable, Scrollable, scrollable::AbsoluteOffset},
        widget::{Id, column, scrollable, space, text_input},
    };

    #[derive(Default)]
    struct Probe {
        offset: Option<f32>,
        focused: Option<bool>,
    }

    impl Operation for Probe {
        fn traverse(&mut self, visit: &mut dyn FnMut(&mut dyn Operation)) {
            visit(self);
        }

        fn scrollable(
            &mut self,
            _: Option<&Id>,
            _: Rectangle,
            _: Rectangle,
            translation: Vector,
            state: &mut dyn Scrollable,
        ) {
            self.offset = Some(translation.y);
            state.scroll_to(AbsoluteOffset {
                x: None,
                y: Some(93.),
            });
        }

        fn focusable(&mut self, _: Option<&Id>, _: Rectangle, state: &mut dyn Focusable) {
            self.focused = Some(state.is_focused());
            state.focus();
        }
    }

    let renderer = Renderer::Secondary(iced_tiny_skia::Renderer::new(Font::DEFAULT, 16.into()));
    let limits = layout::Limits::new(Size::ZERO, Size::new(420., 300.));
    let mut tree = Tree::empty();
    for (hidden, expected) in [
        (true, None),
        (false, Some((0., false))),
        (true, None),
        (true, None),
        (false, Some((93., true))),
    ] {
        let mut window: Element<'_, ()> = view(hidden, || {
            assert!(!hidden);
            column![
                scrollable(space().width(300).height(900)).height(Length::Fill),
                text_input("", "draft").on_input(|_| ()),
            ]
            .into()
        });
        tree.diff(window.as_widget());
        let node = window.as_widget_mut().layout(&mut tree, &renderer, &limits);
        let mut probe = Probe::default();
        window
            .as_widget_mut()
            .operate(&mut tree, Layout::new(&node), &renderer, &mut probe);
        assert_eq!(node.children().is_empty(), hidden);
        assert_eq!(probe.offset.zip(probe.focused), expected);
    }
}
