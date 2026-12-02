//! Selection augments the existing text widgets without changing their layout or paint.
use super::Action;
use campfire_application::chat::web::WebLink;
use iced::{
    Element, Event, Font, Length, Point, Rectangle, Size, Theme,
    advanced::{
        Clipboard, Layout, Shell, Widget, clipboard,
        graphics::text::{Paragraph, cosmic_text},
        layout, renderer,
        text::{self, Paragraph as _},
        widget::{Tree, tree},
    },
    keyboard, mouse,
    widget::{rich_text, text as label},
};
use std::{borrow::Cow, ops::Range};

enum Content<'a> {
    Plain(Cow<'a, str>, Font),
    Rich(&'a [iced::widget::text::Span<'static, WebLink>]),
}

impl Content<'_> {
    fn body(&self) -> String {
        match self {
            Self::Plain(body, _) => body.to_string(),
            Self::Rich(spans) => spans.iter().map(|span| span.text.as_ref()).collect(),
        }
    }

    fn matches(&self, geometry: &Geometry) -> bool {
        match self {
            Self::Plain(current, font) => {
                geometry.spans.is_none() && *font == geometry.font && current == &geometry.body
            }
            Self::Rich(spans) => geometry.spans.as_deref() == Some(*spans),
        }
    }

    fn paragraph(&self, size: f32, line_height: f32, bounds: Size) -> Paragraph {
        let definition = text::Text {
            content: (),
            bounds,
            size: size.into(),
            line_height: line_height.into(),
            font: Font::DEFAULT,
            align_x: text::Alignment::Default,
            align_y: iced::alignment::Vertical::Top,
            shaping: text::Shaping::Advanced,
            wrapping: text::Wrapping::WordOrGlyph,
        };
        match self {
            Self::Plain(body, font) => Paragraph::with_text(text::Text {
                font: *font,
                shaping: text::Shaping::default(),
                ..definition.with_content(body.as_ref())
            }),
            Self::Rich(spans) => Paragraph::with_spans(definition.with_content(*spans)),
        }
    }
}

pub(super) fn plain<'a>(
    body: Cow<'a, str>,
    size: f32,
    line_height: f32,
    font: Font,
) -> Element<'a, Action> {
    let child = label(body.clone())
        .font(font)
        .size(size)
        .line_height(line_height)
        .wrapping(text::Wrapping::WordOrGlyph)
        .width(Length::Fill)
        .into();
    Element::new(Selectable {
        child,
        content: Content::Plain(body, font),
        size,
        line_height,
    })
}

pub(super) fn rich<'a>(
    spans: &'a [iced::widget::text::Span<'static, WebLink>],
) -> Element<'a, Action> {
    let child = rich_text(spans)
        .size(15)
        .line_height(1.42)
        .wrapping(text::Wrapping::WordOrGlyph)
        .width(Length::Fill)
        .on_link_click(Action::OpenLink)
        .into();
    Element::new(Selectable {
        child,
        content: Content::Rich(spans),
        size: 15.0,
        line_height: 1.42,
    })
}

struct Selectable<'a> {
    child: Element<'a, Action>,
    content: Content<'a>,
    size: f32,
    line_height: f32,
}

#[derive(Default)]
struct Selection {
    geometry: Option<Geometry>,
    anchor: usize,
    head: usize,
    dragging: bool,
}

struct Geometry {
    body: String,
    paragraph: Paragraph,
    spans: Option<Vec<iced::widget::text::Span<'static, WebLink>>>,
    font: Font,
}

impl Geometry {
    fn offset(&self, point: Point) -> usize {
        let buffer = self.paragraph.buffer();
        let Some(cursor) = buffer.hit(point.x, point.y) else {
            return if point.y < 0.0 { 0 } else { self.body.len() };
        };
        // Iced's Paragraph::hit_test returns a line-relative byte offset. Use
        // the shaped buffer cursor so explicit newlines and wrapping both work.
        let before: usize = buffer
            .lines
            .iter()
            .take(cursor.line)
            .map(|line| line.text().len() + line.ending().as_str().len())
            .sum();
        (before + cursor.index).min(self.body.len())
    }

    fn cursor(&self, offset: usize) -> cosmic_text::Cursor {
        let mut remaining = offset;
        for (index, line) in self.paragraph.buffer().lines.iter().enumerate() {
            if remaining <= line.text().len() {
                return cosmic_text::Cursor::new(index, remaining);
            }
            remaining = remaining.saturating_sub(line.text().len() + line.ending().as_str().len());
        }
        let last = self.paragraph.buffer().lines.len().saturating_sub(1);
        cosmic_text::Cursor::new(last, self.paragraph.buffer().lines[last].text().len())
    }
}

impl Selection {
    fn range(&self) -> Range<usize> {
        self.anchor.min(self.head)..self.anchor.max(self.head)
    }
    fn selected(&self) -> Option<&str> {
        if self.range().is_empty() {
            return None;
        }
        self.geometry.as_ref()?.body.get(self.range())
    }
    fn clear(&mut self) {
        *self = Self::default();
    }
}

impl iced::advanced::widget::operation::Focusable for Selection {
    fn is_focused(&self) -> bool {
        self.geometry.is_some()
    }
    fn focus(&mut self) {}
    fn unfocus(&mut self) {
        self.clear();
    }
}

impl Widget<Action, Theme, iced::Renderer> for Selectable<'_> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Selection>()
    }
    fn state(&self) -> tree::State {
        tree::State::new(Selection::default())
    }
    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(self.child.as_widget())]
    }
    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.child));
        let selection = tree.state.downcast_mut::<Selection>();
        if selection
            .geometry
            .as_ref()
            .is_some_and(|geometry| !self.content.matches(geometry))
        {
            selection.clear();
        }
    }
    fn size(&self) -> Size<Length> {
        self.child.as_widget().size()
    }
    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        _renderer: &iced::Renderer,
        operation: &mut dyn iced::advanced::widget::Operation,
    ) {
        let selection = tree.state.downcast_mut::<Selection>();
        // Only an active selection participates, so ordinary text labels never
        // add hundreds of keyboard stops. Focusing search/composer clears it.
        if selection.geometry.is_some() {
            operation.focusable(None, layout.bounds(), selection);
        }
    }
    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let node = self
            .child
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits);
        let selection = tree.state.downcast_mut::<Selection>();
        if let Some(geometry) = &mut selection.geometry
            && geometry.paragraph.bounds() != node.size()
        {
            // Room polling relays out the tree frequently. Reuse shaped text
            // while selected instead of shaping it again on every UI tick.
            geometry.paragraph.resize(node.size());
        }
        layout::Node::with_children(node.size(), vec![node])
    }
    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut iced::Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        use iced::advanced::Renderer as _;
        let selection = tree.state.downcast_ref::<Selection>();
        if let Some(geometry) = &selection.geometry
            && !selection.range().is_empty()
            && let Some(clip) = layout.bounds().intersection(viewport)
        {
            let range = selection.range();
            let start = geometry.cursor(range.start);
            let end = geometry.cursor(range.end);
            let color = theme
                .extended_palette()
                .primary
                .base
                .color
                .scale_alpha(0.35);
            for run in geometry.paragraph.buffer().layout_runs() {
                if let Some((left, width)) = run.highlight(start, end) {
                    let highlight = Rectangle {
                        x: layout.bounds().x + left,
                        y: layout.bounds().y + run.line_top,
                        width,
                        height: run.line_height,
                    };
                    if let Some(bounds) = highlight.intersection(&clip) {
                        renderer.fill_quad(
                            renderer::Quad {
                                bounds,
                                ..Default::default()
                            },
                            color,
                        );
                    }
                }
            }
        }
        self.child.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            layout.children().next().unwrap(),
            cursor,
            viewport,
        );
    }
    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &iced::Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Action>,
        viewport: &Rectangle,
    ) {
        let selection = tree.state.downcast_mut::<Selection>();
        let inside = cursor.is_over(layout.bounds()) && cursor.is_over(*viewport);
        // Rich itself does not honor already captured mouse events. An overlay
        // must never activate a link in the message underneath it.
        let mut child_cursor = if shell.is_event_captured() {
            mouse::Cursor::Unavailable
        } else {
            cursor
        };
        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                selection.clear();
                if inside && !shell.is_event_captured() {
                    let geometry = Geometry {
                        body: self.content.body(),
                        spans: match &self.content {
                            Content::Rich(spans) => Some(spans.to_vec()),
                            _ => None,
                        },
                        font: match self.content {
                            Content::Plain(_, font) => font,
                            _ => Font::DEFAULT,
                        },
                        paragraph: self.content.paragraph(
                            self.size,
                            self.line_height,
                            layout.bounds().size(),
                        ),
                    };
                    let offset = geometry.offset(cursor.position_in(layout.bounds()).unwrap());
                    selection.anchor = offset;
                    selection.head = offset;
                    selection.dragging = true;
                    selection.geometry = Some(geometry);
                }
                shell.request_redraw();
            }
            Event::Mouse(mouse::Event::CursorMoved { .. }) if selection.dragging => {
                // Scrollable translates the cursor into content coordinates, but
                // forwards the original window-relative event unchanged. Keep
                // dragging outside its viewport using that same translated cursor.
                if let Some(geometry) = &selection.geometry
                    && let Some(position) = cursor.land().position()
                {
                    selection.head = geometry.offset(Point::new(
                        position.x - layout.bounds().x,
                        position.y - layout.bounds().y,
                    ));
                }
                shell.capture_event();
                shell.request_redraw();
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left))
                if selection.dragging =>
            {
                selection.dragging = false;
                if selection.selected().is_some() {
                    // Reset Rich's pressed link without following it after a drag.
                    child_cursor = mouse::Cursor::Unavailable;
                    shell.capture_event();
                }
                shell.request_redraw();
            }
            Event::Keyboard(keyboard::Event::KeyPressed {
                key,
                physical_key,
                modifiers,
                ..
            }) if modifiers.command()
                && !modifiers.alt()
                && key
                    .to_latin(*physical_key)
                    .is_some_and(|key| key.eq_ignore_ascii_case(&'c')) =>
            {
                if !shell.is_event_captured()
                    && let Some(selected) = selection.selected()
                {
                    clipboard.write(clipboard::Kind::Standard, selected.to_owned());
                    shell.capture_event();
                    return;
                }
            }
            Event::Keyboard(keyboard::Event::KeyPressed {
                key: keyboard::Key::Named(keyboard::key::Named::Escape),
                ..
            })
            | Event::Window(iced::window::Event::Unfocused) => {
                selection.clear();
                shell.request_redraw();
            }
            _ => {}
        }
        self.child.as_widget_mut().update(
            &mut tree.children[0],
            event,
            layout.children().next().unwrap(),
            child_cursor,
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
        renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        let child = self.child.as_widget().mouse_interaction(
            &tree.children[0],
            layout.children().next().unwrap(),
            cursor,
            viewport,
            renderer,
        );
        if child != mouse::Interaction::None {
            child
        } else if cursor.is_over(layout.bounds()) && cursor.is_over(*viewport) {
            mouse::Interaction::Text
        } else {
            mouse::Interaction::None
        }
    }
}

#[cfg(test)]
mod tests;
