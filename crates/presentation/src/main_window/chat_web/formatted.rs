use super::{Action, Panel, appearance};
use crate::localization::tr;
use campfire_application::chat::web::{VideoId, WebLink};
use iced::{
    Element, Font, Length, font,
    widget::{button, column, container, rich_text, row, span, text},
};
use pulldown_cmark::{CodeBlockKind, CowStr, Event, Options, Parser, Tag, TagEnd};
use std::{borrow::Cow, ops::Range};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct InlineFormatting {
    strong: usize,
    emphasis: usize,
    strike: usize,
}

impl InlineFormatting {
    fn marker(&mut self, tag: TagEnd, source: &str) -> Option<(&mut usize, usize)> {
        match tag {
            TagEnd::Strong => Some((&mut self.strong, 2)),
            TagEnd::Emphasis => Some((&mut self.emphasis, 1)),
            TagEnd::Strikethrough => {
                let width = if source.starts_with("~~") { 2 } else { 1 };
                Some((&mut self.strike, width))
            }
            _ => None,
        }
    }
}

struct TextSpan<'a> {
    text: CowStr<'a>,
    formatting: InlineFormatting,
    code: bool,
    link: Option<WebLink>,
}

enum MessageBlock<'a> {
    Text(Vec<TextSpan<'a>>),
    Code { language: CowStr<'a>, text: String },
}

fn append_plain_span<'a>(
    spans: &mut Vec<TextSpan<'a>>,
    text: &'a str,
    formatting: InlineFormatting,
) {
    if !text.is_empty() {
        spans.push(TextSpan {
            text: text.into(),
            formatting,
            code: false,
            link: None,
        });
    }
}

fn message_blocks(message: &str) -> Option<Vec<MessageBlock<'_>>> {
    let mut blocks = Vec::new();
    let mut spans = Vec::new();
    let mut formatting = InlineFormatting::default();
    let mut cursor = 0;
    let mut events = Parser::new_ext(message, Options::ENABLE_STRIKETHROUGH).into_offset_iter();
    while let Some((event, range)) = events.next() {
        match event {
            Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(language))) => {
                let preceding = message
                    .get(cursor..range.start)?
                    .trim_end_matches(['\r', '\n']);
                append_plain_span(&mut spans, preceding, formatting);
                if !spans.is_empty() {
                    blocks.push(MessageBlock::Text(std::mem::take(&mut spans)));
                }
                let mut text = String::new();
                for (code_event, _) in events.by_ref() {
                    match code_event {
                        Event::Text(line) => text.push_str(&line),
                        Event::End(TagEnd::CodeBlock) => break,
                        _ => {}
                    }
                }
                blocks.push(MessageBlock::Code { language, text });
                cursor = range.end;
                let remainder = message.get(cursor..)?;
                if let Some(after_line) = remainder
                    .strip_prefix("\r\n")
                    .or_else(|| remainder.strip_prefix('\n'))
                {
                    cursor = message.len() - after_line.len();
                }
            }
            Event::Start(Tag::Link { dest_url, .. })
                if let Some(url) = WebLink::parse(&dest_url) =>
            {
                append_plain_span(&mut spans, message.get(cursor..range.start)?, formatting);
                let mut label = String::new();
                for (label_event, _) in events.by_ref() {
                    match label_event {
                        Event::Text(text) | Event::Code(text) => label.push_str(&text),
                        Event::SoftBreak | Event::HardBreak => label.push(' '),
                        Event::End(TagEnd::Link) => break,
                        _ => {}
                    }
                }
                if label.is_empty() {
                    label.push_str(url.as_str());
                }
                spans.push(TextSpan {
                    text: label.into(),
                    formatting,
                    code: false,
                    link: Some(url),
                });
                cursor = range.end;
            }
            Event::Start(tag) => {
                let before = formatting;
                if let Some((depth, width)) =
                    formatting.marker(tag.to_end(), message.get(range.clone())?)
                {
                    append_plain_span(&mut spans, message.get(cursor..range.start)?, before);
                    cursor = range.start + width;
                    *depth += 1;
                }
            }
            Event::End(tag) => {
                let before = formatting;
                if let Some((depth, width)) = formatting.marker(tag, message.get(range.clone())?) {
                    append_plain_span(
                        &mut spans,
                        message.get(cursor..range.end.checked_sub(width)?)?,
                        before,
                    );
                    cursor = range.end;
                    *depth = depth.checked_sub(1)?;
                }
            }
            Event::Code(text) => {
                append_plain_span(&mut spans, message.get(cursor..range.start)?, formatting);
                spans.push(TextSpan {
                    text,
                    formatting,
                    code: true,
                    link: None,
                });
                cursor = range.end;
            }
            _ => {}
        }
    }
    append_plain_span(&mut spans, message.get(cursor..)?, formatting);
    if !spans.is_empty() {
        blocks.push(MessageBlock::Text(spans));
    }
    Some(blocks)
}

fn bare_web_link(token: &str) -> Option<(Range<usize>, WebLink)> {
    let candidate = token.trim_start_matches(['(', '[', '{', '\'', '"', '«', '<']);
    if !candidate.contains("://") {
        return None;
    }
    let start = token.len() - candidate.len();
    let mut end = candidate
        .trim_end_matches(|character: char| {
            character.is_whitespace()
                || matches!(
                    character,
                    '.' | ',' | '!' | '?' | ';' | ':' | '\'' | '"' | '»' | '>'
                )
        })
        .len();
    let delimiters = [('(', ')'), ('[', ']'), ('{', '}')];
    let mut trailing_closers = delimiters.map(|(opening, closing)| {
        candidate[..end]
            .matches(closing)
            .count()
            .saturating_sub(candidate[..end].matches(opening).count())
    });
    while let Some(delimiter) = candidate[..end]
        .chars()
        .next_back()
        .and_then(|last| delimiters.iter().position(|&(_, closing)| closing == last))
        .filter(|&index| trailing_closers[index] > 0)
    {
        trailing_closers[delimiter] -= 1;
        end -= 1;
    }
    Some((start..start + end, WebLink::parse(&candidate[..end])?))
}

fn youtube_ids(text: &str) -> Vec<VideoId> {
    const LINK_PREFIXES: [&str; 2] = ["http://", "https://"];
    if !LINK_PREFIXES.iter().any(|prefix| text.contains(prefix)) {
        return Vec::new();
    }
    let mut cards = Vec::new();
    let mut hidden_text = 0_u32;
    let mut push_link = |candidate: &str| {
        if cards.len() < 3
            && let Some(id) = WebLink::parse(candidate).and_then(|url| url.youtube_id())
            && !cards.contains(&id)
        {
            cards.push(id);
        }
    };
    for event in Parser::new(text) {
        match event {
            Event::Start(Tag::Link { dest_url, .. }) => {
                if hidden_text == 0 {
                    push_link(&dest_url);
                }
                hidden_text += 1;
            }
            Event::Start(Tag::CodeBlock(_) | Tag::Image { .. }) => hidden_text += 1,
            Event::End(TagEnd::CodeBlock | TagEnd::Link | TagEnd::Image) => {
                hidden_text = hidden_text.saturating_sub(1);
            }
            Event::Text(fragment) if hidden_text == 0 => {
                for candidate in fragment.split_whitespace() {
                    let candidate = candidate.trim_start_matches(['(', '[', '{', '\'', '"']);
                    if LINK_PREFIXES
                        .iter()
                        .any(|prefix| candidate.starts_with(prefix))
                    {
                        push_link(
                            candidate.trim_end_matches([')', ']', '}', '.', ',', '!', '\'', '"']),
                        );
                    }
                }
            }
            _ => {}
        }
    }
    cards
}

enum RenderBlock {
    Paragraph(Vec<iced::widget::text::Span<'static, WebLink>>),
    Code(String, String),
}

/// Parsed once when a timeline entry arrives or is edited.
#[derive(Default)]
pub(in crate::main_window) struct Formatted {
    blocks: Vec<RenderBlock>,
    videos: Vec<VideoId>,
}

impl Formatted {
    pub(in crate::main_window) fn parse(body: &str) -> Self {
        if !body.contains(['*', '_', '~', '`', '[']) && !body.contains("://") {
            return Self::default();
        }
        let Some(raw) = message_blocks(body) else {
            return Self::default();
        };
        let mut blocks = Vec::new();
        for block in raw {
            match block {
                MessageBlock::Code { language, text } => {
                    blocks.push(RenderBlock::Code(language.into_string(), text))
                }
                MessageBlock::Text(raw_spans) => {
                    let mut rendered = Vec::new();
                    for item in raw_spans {
                        let mut append = |fragment: &str, link: Option<WebLink>| {
                            if fragment.is_empty() {
                                return;
                            }
                            let font = Font {
                                weight: if item.formatting.strong > 0 {
                                    font::Weight::Bold
                                } else {
                                    font::Weight::Normal
                                },
                                style: if item.formatting.emphasis > 0 {
                                    font::Style::Italic
                                } else {
                                    font::Style::Normal
                                },
                                ..if item.code {
                                    Font::MONOSPACE
                                } else {
                                    Font::DEFAULT
                                }
                            };
                            let linked = link.is_some();
                            let span = span(fragment.to_owned())
                                .font(font)
                                .strikethrough(item.formatting.strike > 0)
                                .underline(linked)
                                .link_maybe(link);
                            rendered.push(if linked {
                                span.color(iced::Color::from_rgb8(94, 159, 230))
                            } else {
                                span
                            });
                        };
                        if item.code || item.link.is_some() || !item.text.contains("://") {
                            append(&item.text, item.link);
                        } else {
                            let mut pending = 0;
                            let mut start = 0;
                            for token in item.text.split_inclusive(char::is_whitespace) {
                                if let Some((range, url)) = bare_web_link(token) {
                                    append(&item.text[pending..start + range.start], None);
                                    append(&token[range.clone()], Some(url));
                                    pending = start + range.end;
                                }
                                start += token.len();
                            }
                            append(&item.text[pending..], None);
                        }
                    }
                    blocks.push(RenderBlock::Paragraph(rendered));
                }
            }
        }
        Self {
            blocks,
            videos: youtube_ids(body),
        }
    }

    pub(in crate::main_window) fn view<'a>(
        &'a self,
        fallback: &'a str,
        web: &'a Panel,
    ) -> Element<'a, Action> {
        let body = self.text_view(fallback.into());
        if self.videos.is_empty() {
            return body;
        }
        self.videos
            .iter()
            .fold(column![body].spacing(4), |rows, id| {
                rows.push(web.card(*id))
            })
            .into()
    }

    pub(in crate::main_window) fn text_view<'a>(
        &'a self,
        fallback: Cow<'a, str>,
    ) -> Element<'a, Action> {
        if self.blocks.is_empty() {
            return text(fallback).size(15).line_height(1.42).into();
        }
        let mut content = column![].spacing(4).width(Length::Fill);
        for block in &self.blocks {
            content = match block {
                RenderBlock::Paragraph(spans) => content.push(
                    rich_text(spans.as_slice())
                        .size(15)
                        .line_height(1.42)
                        .on_link_click(Action::OpenLink),
                ),
                RenderBlock::Code(language, code) => content.push(
                    container(
                        column![
                            row![
                                text(language).size(12).width(Length::Fill),
                                button(tr!(copy_code))
                                    .style(appearance::quiet)
                                    .on_press_with(|| Action::Copy(code.clone()))
                            ],
                            text(code).font(Font::MONOSPACE).size(14)
                        ]
                        .spacing(4),
                    )
                    .padding(8)
                    .style(|theme| appearance::card(theme, 8.0)),
                ),
            }
        }
        content.into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn web_links_discard_chat_punctuation_but_keep_balanced_url_parentheses() {
        let token = "«https://example.com/wiki/Page_(name)», ";
        let (range, url) = bare_web_link(token).unwrap();
        assert_eq!(&token[range], "https://example.com/wiki/Page_(name)");
        assert_eq!(url.as_str(), "https://example.com/wiki/Page_(name)");
        for invalid in [
            "file:///image.png",
            "javascript://host",
            "https://user@site.example",
            "https://example.org\\folder",
        ] {
            assert!(WebLink::parse(invalid).is_none());
        }
    }

    #[test]
    fn previews_are_limited_to_three_distinct_visible_youtube_links() {
        let body = "https://example.org/movie.mp4 [Video](https://www.youtube.com/watch?v=7lCDEYXw3mM) https://youtu.be/7lCDEYXw3mM, https://youtube.com/shorts/Dn_w8yJWCnE `https://youtu.be/aaaaaaaaaaa` https://youtube.com.example/watch?v=bbbbbbbbbbb https://youtube.com/live/ccccccccccc https://youtu.be/ddddddddddd";
        let ids = youtube_ids(body);
        assert_eq!(
            ids.iter().map(VideoId::as_str).collect::<Vec<_>>(),
            ["7lCDEYXw3mM", "Dn_w8yJWCnE", "ccccccccccc"]
        );
        assert!(youtube_ids("    https://youtu.be/aaaaaaaaaaa\n").is_empty());
        assert!(youtube_ids("https://youtube.com:444/watch?v=bbbbbbbbbbb").is_empty());
        assert!(youtube_ids("https://someone@youtube.com/watch?v=bbbbbbbbbbb").is_empty());
    }
}
