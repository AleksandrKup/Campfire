//! Read-only rendering for controls without a native disabled state in Iced.
use super::Message;
use iced::{
    Element, Length, Rectangle, Renderer, Size, Theme,
    advanced::{Layout, Widget, layout, renderer, widget::Tree},
    mouse,
};

pub(super) fn when(disabled: bool, content: Element<'_, Message>) -> Element<'_, Message> {
    if disabled {
        Element::new(ReadOnly { content })
    } else {
        content
    }
}

struct ReadOnly<'a> {
    content: Element<'a, Message>,
}

impl Widget<Message, Theme, Renderer> for ReadOnly<'_> {
    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.content
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits)
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        self.content.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            layout,
            mouse::Cursor::Unavailable,
            viewport,
        );
    }
}
