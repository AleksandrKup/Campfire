//! A single-line label with a measured, grapheme-safe ellipsis. Iced's
//! Wrapping::None alone clips a glyph wherever the parent happens to end.
use iced::{
    Color, Element, Font, Length, Rectangle, Renderer, Size, Theme,
    advanced::{
        Layout, Widget, layout, renderer,
        text::Renderer as TextRenderer,
        widget::{Tree, tree},
    },
    mouse,
    widget::text,
};
use std::borrow::Cow;
use unicode_segmentation::UnicodeSegmentation;

pub(in crate::main_window) struct Label<'a> {
    value: Cow<'a, str>,
    size: f32,
    font: Option<Font>,
    color: Option<Color>,
}

pub(in crate::main_window) fn single_line<'a>(
    value: impl Into<Cow<'a, str>>,
    size: f32,
) -> Label<'a> {
    Label {
        value: value.into(),
        size,
        font: None,
        color: None,
    }
}

impl Label<'_> {
    pub(in crate::main_window) fn font(mut self, font: Font) -> Self {
        self.font = Some(font);
        self
    }

    pub(in crate::main_window) fn color(mut self, color: Color) -> Self {
        self.color = Some(color);
        self
    }
}

#[derive(Default)]
struct State {
    paragraph: text::State<<Renderer as TextRenderer>::Paragraph>,
    source: String,
    format: Option<(f32, f32, Font)>,
}

impl State {
    fn fit(&mut self, renderer: &Renderer, label: &Label<'_>, width: f32) {
        let font = label.font.unwrap_or_else(|| renderer.default_font());
        let key = (width, label.size, font);
        if self.format == Some(key) && self.source == label.value {
            return;
        }
        self.format = Some(key);
        if self.source != label.value {
            self.source.clear();
            self.source.push_str(&label.value);
        }
        let format = text::Format {
            font: Some(font),
            size: Some(label.size.into()),
            wrapping: text::Wrapping::None,
            ..Default::default()
        };
        let limits = layout::Limits::new(Size::ZERO, Size::new(f32::INFINITY, f32::INFINITY));
        let mut fits = |value: &str| {
            text::layout(&mut self.paragraph, renderer, &limits, value, format);
            self.paragraph.min_width() <= width
        };
        let line = self.source.lines().next().unwrap_or_default();
        if line.len() == self.source.len() && fits(line) {
            return;
        }
        // Only a changed label or a changed layout needs shaping. Never cut
        // inside an emoji sequence, a combining accent or a UTF-8 character.
        let mut ends: Vec<_> = line
            .grapheme_indices(true)
            .map(|(index, _)| index)
            .collect();
        if line.len() != self.source.len() {
            ends.push(line.len());
        }
        let mut shortened = String::with_capacity(line.len() + '…'.len_utf8());
        let count = ends.partition_point(|&end| {
            shortened.clear();
            shortened.push_str(line[..end].trim_end());
            shortened.push('…');
            fits(&shortened)
        });
        shortened.clear();
        if count > 0 {
            shortened.push_str(line[..ends[count - 1]].trim_end());
            shortened.push('…');
        }
        fits(&shortened);
    }
}

impl<Message> Widget<Message, Theme, Renderer> for Label<'_> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }
    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }
    fn size(&self) -> Size<Length> {
        Size::new(Length::Shrink, Length::Shrink)
    }
    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let state = tree.state.downcast_mut::<State>();
        state.fit(renderer, self, limits.max().width);
        layout::Node::new(limits.resolve(
            Length::Shrink,
            Length::Shrink,
            state.paragraph.min_bounds(),
        ))
    }
    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        _: &Theme,
        defaults: &renderer::Style,
        layout: Layout<'_>,
        _: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let Some(clip) = layout.bounds().intersection(viewport) else {
            return;
        };
        let state = tree.state.downcast_ref::<State>();
        text::draw(
            renderer,
            defaults,
            layout.bounds(),
            state.paragraph.raw(),
            text::Style { color: self.color },
            &clip,
        );
    }
}

impl<'a, Message: 'a> From<Label<'a>> for Element<'a, Message> {
    fn from(label: Label<'a>) -> Self {
        Element::new(label)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn short_names_survive_and_long_names_never_split_a_grapheme_or_a_line() {
        let renderer = Renderer::Secondary(iced_tiny_skia::Renderer::new(Font::DEFAULT, 16.into()));
        let mut state = State::default();
        for name in [
            "ОченьДлинноеИмяБезПробелов",
            "Дру́г 👩‍💻 показывает экран",
            "Иван\nещё строка",
        ] {
            let label = single_line(name, 14.);
            for width in [0., 4., 23., 67., 95., 145., 1000.] {
                state.fit(&renderer, &label, width);
                let visible = state.paragraph.content();
                assert!(visible.is_empty() || state.paragraph.min_width() <= width);
                assert!(!visible.contains('\n'));
                if width == 1000. && !name.contains('\n') {
                    assert_eq!(visible, name);
                } else if let Some(prefix) = visible.strip_suffix('…') {
                    assert!(name.starts_with(prefix));
                    assert!(name.grapheme_indices(true).any(|(i, _)| i == prefix.len()));
                } else {
                    assert!(visible.is_empty() || visible == name);
                }
            }
        }
        state.fit(&renderer, &single_line("Анна", 14.), 120.);
        assert_eq!(state.paragraph.content(), "Анна");
    }
}
