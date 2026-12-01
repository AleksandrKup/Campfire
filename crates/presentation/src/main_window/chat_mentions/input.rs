//! Exposes the native Iced selection of the room composer as a widget operation.

use super::COMPOSER_ID;
use iced::{
    Element, Event, Length, Rectangle, Renderer, Size, Task, Theme,
    advanced::{
        Clipboard, Layout, Shell, Widget, layout, mouse, renderer, text,
        widget::{Id, Operation, Tree, operate, operation::Outcome, tree},
    },
    widget::text_input,
};
use std::{any::Any, ops::Range};

type InputState = text_input::State<<Renderer as text::Renderer>::Paragraph>;

pub(super) fn selection(value: &str) -> Task<Option<Range<usize>>> {
    operate(ReadSelection {
        current: text_input::Value::new(value),
        range: None,
    })
}

struct ReadSelection {
    current: text_input::Value,
    range: Option<Range<usize>>,
}

impl Operation<Option<Range<usize>>> for ReadSelection {
    fn traverse(&mut self, descend: &mut dyn FnMut(&mut dyn Operation<Option<Range<usize>>>)) {
        descend(self);
    }

    fn custom(&mut self, id: Option<&Id>, _bounds: Rectangle, state: &mut dyn Any) {
        if id == Some(&Id::new(COMPOSER_ID))
            && let Some(state) = state.downcast_ref::<InputState>()
        {
            self.range = Some(match state.cursor().state(&self.current) {
                text_input::cursor::State::Index(index) => index..index,
                text_input::cursor::State::Selection { start, end } => {
                    start.min(end)..start.max(end)
                }
            });
        }
    }

    fn finish(&self) -> Outcome<Option<Range<usize>>> {
        Outcome::Some(self.range.clone())
    }
}

pub(super) fn view<'a>(
    input: text_input::TextInput<'a, super::super::Message>,
) -> Element<'a, super::super::Message> {
    Element::new(ComposerInput(input.id(Id::new(COMPOSER_ID))))
}

struct ComposerInput<'a>(text_input::TextInput<'a, super::super::Message>);

impl Widget<super::super::Message, Theme, Renderer> for ComposerInput<'_> {
    fn size(&self) -> Size<Length> {
        Widget::size(&self.0)
    }

    fn tag(&self) -> tree::Tag {
        self.0.tag()
    }

    fn state(&self) -> tree::State {
        self.0.state()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        Widget::layout(&mut self.0, tree, renderer, limits)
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
        Widget::draw(
            &self.0, tree, renderer, theme, style, layout, cursor, viewport,
        );
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        // Share this widget's existing TextInput state with selection-reading operations.
        operation.custom(
            Some(&Id::new(COMPOSER_ID)),
            layout.bounds(),
            tree.state.downcast_mut::<InputState>(),
        );
        self.0.operate(tree, layout, renderer, operation);
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, super::super::Message>,
        viewport: &Rectangle,
    ) {
        self.0.update(
            tree, event, layout, cursor, renderer, clipboard, shell, viewport,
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
        self.0
            .mouse_interaction(tree, layout, cursor, viewport, renderer)
    }
}
