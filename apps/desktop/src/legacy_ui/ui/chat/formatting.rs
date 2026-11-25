use crate::localization::tr;
use crate::ui::theme;
use eframe::egui::{self, RichText, text::LayoutJob};
use pulldown_cmark::{CodeBlockKind, CowStr, Event, Options, Parser, Tag, TagEnd};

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

pub(crate) fn show_with_mentions(
    interface: &mut egui::Ui,
    text: &str,
    mention_names: &std::collections::HashMap<String, String>,
) {
    if !text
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
                for span in spans {
                    let rendered = if span.code {
                        span.text.to_string()
                    } else {
                        crate::chat::mentions::display_text(span.text.as_ref(), mention_names)
                    };
                    let mut rich = RichText::new(rendered);
                    if span.code {
                        rich = rich.code().monospace();
                    } else if span.formatting.strong > 0 {
                        rich = rich.family(theme::bold_font_family()).strong();
                    }
                    if span.formatting.emphasis > 0 {
                        rich = rich.italics();
                    }
                    if span.formatting.strike > 0 {
                        rich = rich.strikethrough();
                    }
                    rich.append_to(
                        &mut job,
                        interface.style(),
                        egui::FontSelection::Default,
                        egui::Align::Center,
                    );
                }
                interface.add(egui::Label::new(job).selectable(true));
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
            ".. жирный и курсив чёрк **код** [имя](https://example.com)\nконец"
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
