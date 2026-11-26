use crate::localization::tr;
use crate::ui::theme;
use eframe::egui::{self, RichText, text::LayoutJob};
use pulldown_cmark::{CodeBlockKind, CowStr, Event, Options, Parser, Tag, TagEnd};
use std::ops::Range;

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
    link: Option<reqwest::Url>,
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
            Event::Start(Tag::Link { dest_url, .. }) if let Some(url) = web_url(&dest_url) => {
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

pub(crate) fn show(interface: &mut egui::Ui, text: &str) {
    show_with_mentions(interface, text, &std::collections::HashMap::new());
}

fn web_url(text: &str) -> Option<reqwest::Url> {
    if text.len() > 2048
        || text.chars().any(|character| {
            character.is_control() || character.is_whitespace() || character == '\\'
        })
    {
        return None;
    }
    let (scheme, _) = text.split_once("://")?;
    if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
        return None;
    }
    let url = reqwest::Url::parse(text).ok()?;
    (url.has_host() && url.username().is_empty() && url.password().is_none()).then_some(url)
}

fn bare_web_link(token: &str) -> Option<(Range<usize>, reqwest::Url)> {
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
    Some((start..start + end, web_url(&candidate[..end])?))
}

struct MessageLink {
    characters: Range<usize>,
    url: reqwest::Url,
}

fn show_linked_text(interface: &mut egui::Ui, job: LayoutJob, links: &[MessageLink]) {
    if links.is_empty() {
        interface.add(egui::Label::new(job).selectable(true));
        return;
    }
    let (origin, galley, response) = egui::Label::new(job)
        .selectable(true)
        .wrap()
        .layout_in_ui(interface);
    if !interface.is_rect_visible(response.rect) {
        return;
    }
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Label, response.enabled(), galley.text())
    });
    let mut row_start = 0;
    for row in &galley.rows {
        let row_end = row_start + row.char_count_excluding_newline().0;
        for link in links
            .iter()
            .filter(|link| link.characters.start < row_end && link.characters.end > row_start)
        {
            use egui::epaint::text::CharIndex;
            let first = link.characters.start.saturating_sub(row_start);
            let last = link.characters.end.min(row_end) - row_start;
            let x = |column| origin.x + row.pos.x + row.x_offset(CharIndex(column));
            let rect = egui::Rect::from_min_max(
                egui::pos2(x(first), origin.y + row.pos.y),
                egui::pos2(x(last), origin.y + row.pos.y + row.size.y),
            );
            if !rect.is_positive() || !interface.is_rect_visible(rect) {
                continue;
            }
            let first_segment = link.characters.start >= row_start;
            let sense = if first_segment {
                egui::Sense::click()
            } else {
                egui::Sense::click() - egui::Sense::FOCUSABLE
            };
            let interaction = interface
                .interact(
                    rect,
                    response.id.with((link.characters.start, row_start)),
                    sense,
                )
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(link.url.as_str());
            if first_segment {
                interaction.widget_info(|| {
                    egui::WidgetInfo::labeled(
                        egui::WidgetType::Link,
                        interaction.enabled(),
                        link.url.as_str(),
                    )
                });
            }
            crate::ui::keyboard::focus_outline(interface, &interaction, 2.0, theme::accent_color());
            if interaction.clicked() {
                interface
                    .ctx()
                    .open_url(egui::OpenUrl::new_tab(link.url.as_str()));
            }
        }
        row_start += row.char_count_including_newline().0;
    }
    egui::text_selection::LabelSelectionState::label_text_selection(
        interface,
        &response,
        origin,
        galley,
        interface.visuals().text_color(),
        egui::Stroke::NONE,
    );
}

pub(crate) fn show_with_mentions(
    interface: &mut egui::Ui,
    text: &str,
    mention_names: &std::collections::HashMap<String, String>,
) {
    let has_web_url = text.contains("://");
    if !has_web_url
        && !text
            .bytes()
            .any(|byte| matches!(byte, b'*' | b'_' | b'~' | b'`'))
    {
        interface.label(crate::chat::mentions::display_text(text, mention_names));
        return;
    }
    let Some(blocks) = message_blocks(text) else {
        interface.label(text);
        return;
    };
    for block in blocks {
        match block {
            MessageBlock::Text(spans) => {
                let mut job = LayoutJob::default();
                let mut links = Vec::new();
                for span in spans {
                    let mut append = |text: &str, url: Option<reqwest::Url>| {
                        if text.is_empty() {
                            return;
                        }
                        let rendered = if span.code {
                            text.into()
                        } else {
                            crate::chat::mentions::display_text(text, mention_names)
                        };
                        let mut styled = RichText::new(rendered);
                        if span.code {
                            styled = styled.code().monospace();
                        } else if span.formatting.strong > 0 {
                            styled = styled.family(theme::bold_font_family()).strong();
                        }
                        if span.formatting.emphasis > 0 {
                            styled = styled.italics();
                        }
                        if span.formatting.strike > 0 {
                            styled = styled.strikethrough();
                        }
                        if let Some(url) = url {
                            let start = job.text.chars().count();
                            links.push(MessageLink {
                                characters: start..start + styled.text().chars().count(),
                                url,
                            });
                            styled = styled
                                .color(interface.visuals().hyperlink_color)
                                .underline();
                        }
                        styled.append_to(
                            &mut job,
                            interface.style(),
                            egui::FontSelection::Default,
                            egui::Align::Center,
                        );
                    };
                    if span.code || span.link.is_some() || !has_web_url {
                        append(&span.text, span.link);
                        continue;
                    }
                    let mut pending_start = 0;
                    let mut token_start = 0;
                    for token in span.text.split_inclusive(char::is_whitespace) {
                        if let Some((range, url)) = bare_web_link(token) {
                            append(&span.text[pending_start..token_start + range.start], None);
                            append(&token[range.clone()], Some(url));
                            pending_start = token_start + range.end;
                        }
                        token_start += token.len();
                    }
                    append(&span.text[pending_start..], None);
                }
                show_linked_text(interface, job, &links);
            }
            MessageBlock::Code { language, text } => show_code(interface, &language, &text),
        }
    }
}

fn show_code(interface: &mut egui::Ui, language: &str, text: &str) {
    egui::Frame::new()
        .fill(theme::surface_color())
        .corner_radius(8)
        .inner_margin(egui::Margin::same(10))
        .show(interface, |interface| {
            interface.horizontal_wrapped(|interface| {
                if let Some(language) = language.split_whitespace().next() {
                    interface.label(
                        RichText::new(language)
                            .small()
                            .color(theme::muted_text_color()),
                    );
                }
                if interface.small_button(tr!(copy_code)).clicked() {
                    interface.ctx().copy_text(text.to_owned());
                }
            });
            interface.add(
                egui::Label::new(
                    RichText::new(text.strip_suffix('\n').unwrap_or(text)).monospace(),
                )
                .selectable(true)
                .wrap(),
            );
        });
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
        for rejected in [
            "file:///image.png",
            "javascript://host",
            "https://user@site.example",
        ] {
            assert!(web_url(rejected).is_none());
        }
    }

    #[test]
    fn clicking_a_wrapped_link_opens_only_its_http_destination() {
        let context = egui::Context::default();
        let link = format!("https://example.com/{}", "long-path-".repeat(9));
        let render = |events| {
            context.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |interface| {
                    interface.set_width(155.0);
                    show(interface, &link);
                },
            )
        };
        let mut initial = render(Vec::new());
        let shape = initial
            .shapes
            .iter()
            .find_map(|clipped| match &clipped.shape {
                egui::Shape::Text(shape) if shape.galley.text() == link => Some(shape),
                _ => None,
            })
            .unwrap();
        assert!(shape.galley.rows.len() > 2);
        let position = shape.pos + shape.galley.rows[1].rect().center().to_vec2();
        initial.textures_delta.clear();
        let events = |pressed| {
            vec![
                egui::Event::PointerMoved(position),
                egui::Event::PointerButton {
                    pos: position,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ]
        };
        render(events(true)).textures_delta.clear();
        let mut clicked = render(events(false));
        assert!(clicked.platform_output.commands.iter().any(|command| {
            matches!(command, egui::OutputCommand::OpenUrl(url) if url.url == link)
        }));
        clicked.textures_delta.clear();
    }

    #[test]
    fn rendered_mentions_use_the_current_name_but_inline_code_keeps_the_literal_token() {
        let identity = "ab".repeat(32);
        let names = std::collections::HashMap::from([(identity.clone(), "Player".into())]);
        let context = egui::Context::default();
        theme::apply_theme(&context);
        let mut output = context.run_ui(egui::RawInput::default(), |interface| {
            show_with_mentions(
                interface,
                &format!("**<@{identity}>** `<@{identity}>`"),
                &names,
            );
        });
        let rendered: String = output
            .shapes
            .iter()
            .filter_map(|clipped| {
                if let egui::Shape::Text(text) = &clipped.shape {
                    Some(text.galley.job.text.as_str())
                } else {
                    None
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
        output.textures_delta.clear();
        assert!(rendered.contains("@Player"), "{rendered}");
        assert!(rendered.contains(&format!("<@{identity}>")), "{rendered}");
    }

    #[test]
    fn styled_unicode_and_inline_code_preserve_unrecognized_syntax() {
        let blocks = message_blocks(
            ".. **жирный и *курсив*** ~~чёрк~~ `**код**` [имя](https://example.com)\nконец",
        )
        .unwrap();
        let [MessageBlock::Text(spans)] = blocks.as_slice() else {
            panic!("Expected inline text")
        };
        assert_eq!(
            spans
                .iter()
                .map(|span| span.text.as_ref())
                .collect::<String>(),
            ".. жирный и курсив чёрк **код** имя\nконец"
        );
        let emphasized = spans
            .iter()
            .find(|span| span.text.as_ref() == "курсив")
            .unwrap();
        assert_eq!(emphasized.formatting.strong, 1);
        assert_eq!(emphasized.formatting.emphasis, 1);
        assert!(
            spans
                .iter()
                .any(|span| span.code && span.text.as_ref() == "**код**")
        );
    }

    #[test]
    fn fenced_code_keeps_indent_and_delimiters_inside_the_block() {
        let blocks = message_blocks("до\n```rust\n    **текст**\n```\nпосле").unwrap();
        let [
            MessageBlock::Text(before),
            MessageBlock::Code { language, text },
            MessageBlock::Text(after),
        ] = blocks.as_slice()
        else {
            panic!("Expected a framed code block between text")
        };
        assert_eq!(before[0].text.as_ref(), "до");
        assert_eq!(language.as_ref(), "rust");
        assert_eq!(text, "    **текст**\n");
        assert_eq!(after[0].text.as_ref(), "после");
    }

    #[test]
    fn formatted_text_and_code_render_with_the_application_fonts() {
        let context = egui::Context::default();
        theme::apply_theme(&context);
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(270.0, 400.0),
            )),
            ..Default::default()
        };
        let mut output = context.run_ui(input, |interface| {
            show(
                interface,
                "**полужирный** *курсив*\n```text\nдлинная строка кода\n```",
            );
        });
        output.textures_delta.clear();
        assert!(
            output
                .shapes
                .iter()
                .any(|shape| matches!(shape.shape, egui::Shape::Text(_)))
        );
    }
}
