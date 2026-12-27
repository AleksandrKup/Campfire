//! Keep widget state when the OS hides a window or the chat drops its oldest rows.
use iced::{
    Element, Event, Length, Rectangle, Renderer, Size, Theme, Vector,
    advanced::{
        Clipboard, Layout, Shell, Widget, layout, overlay, renderer,
        widget::{Operation, Tree, tree},
    },
    mouse,
    widget::{Column, Id},
};

pub(super) fn view<'a, Message: 'a>(
    hidden: bool,
    content: impl FnOnce() -> Element<'a, Message>,
) -> Element<'a, Message> {
    Element::new(Retained {
        content: (!hidden).then(content),
        keys: Vec::new(),
    })
}

pub(in crate::main_window) fn message_rows<'a, Message: 'a>(
    column: Column<'a, Message>,
    keys: Vec<Id>,
) -> Element<'a, Message> {
    Element::new(Retained {
        content: Some(column.into()),
        keys,
    })
}

struct Retained<'a, Message> {
    content: Option<Element<'a, Message>>,
    keys: Vec<Id>,
}

struct State {
    visible: bool,
    keys: Vec<Id>,
}

impl<Message> Widget<Message, Theme, Renderer> for Retained<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State {
            visible: self.content.is_some(),
            keys: self.keys.clone(),
        })
    }

    fn children(&self) -> Vec<Tree> {
        self.content.iter().map(Tree::new).collect()
    }

    fn diff(&self, tree: &mut Tree) {
        let state = tree.state.downcast_mut::<State>();
        if let Some(content) = &self.content {
            state.visible = true;
            if state.keys != self.keys {
                // Iced 0.14 keyed_column still zips equal-length lists by index.
                // Keep the overlap of the two sliding windows, then let Column
                // reconcile the surviving rows and build the new tail normally.
                let old = &state.keys;
                let start = self
                    .keys
                    .first()
                    .and_then(|id| old.iter().position(|k| k == id))
                    .unwrap_or(old.len());
                let keep = old[start..]
                    .iter()
                    .zip(&self.keys)
                    .take_while(|(a, b)| a == b)
                    .count();
                let rows = &mut tree.children[0].children;
                rows.drain(..start);
                rows.truncate(keep);
                state.keys.clone_from(&self.keys);
            }
            tree.diff_children(std::slice::from_ref(content));
        } else if std::mem::take(&mut state.visible) {
            // Walk once on the transition, never on subsequent background events.
            crate::live_video::release_window_tiles(tree);
        }
    }

    fn size(&self) -> Size<Length> {
        self.content
            .as_ref()
            .map_or(Size::new(Length::Fill, Length::Fill), |child| {
                child.as_widget().size()
            })
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        match &mut self.content {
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
        if let Some(child) = &mut self.content {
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
        if let Some(child) = &mut self.content {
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
        if let Some(child) = &self.content {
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
        self.content
            .as_ref()
            .map_or(mouse::Interaction::None, |child| {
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
        self.content.as_mut()?.as_widget_mut().overlay(
            &mut tree.children[0],
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}

#[test]
fn rolling_chat_keeps_the_same_rows_state_when_the_first_message_expires() {
    use crate::main_window::MAX_VISIBLE_MESSAGES as LIMIT;
    use iced::widget::{column, text_input};
    type Input = text_input::State<<Renderer as iced::advanced::text::Renderer>::Paragraph>;

    let ids: Vec<_> = (0..=LIMIT).map(|_| Id::unique()).collect();
    let page = |start: usize| {
        let rows: Column<'_, ()> =
            column((0..LIMIT).map(|_| text_input("", "row").on_input(|_| ()).into()));
        message_rows(rows, ids[start..start + LIMIT].to_vec())
    };
    let mut tree = Tree::new(page(0).as_widget());
    let middle = LIMIT / 2;
    for index in [0, middle] {
        tree.children[0].children[index]
            .state
            .downcast_mut::<Input>()
            .focus();
    }
    tree.diff(page(1).as_widget());
    let rows = &tree.children[0].children;
    assert_eq!(rows.len(), LIMIT);
    for (index, row) in rows.iter().enumerate() {
        assert_eq!(
            row.state.downcast_ref::<Input>().is_focused(),
            index == middle - 1
        );
    }
}

#[test]
fn hidden_windows_skip_content_and_restore_scroll_and_input_focus() {
    use iced::{
        Font,
        advanced::widget::operation::{Focusable, Scrollable, scrollable::AbsoluteOffset},
        widget::{column, scrollable, space, text_input},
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
