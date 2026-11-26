use std::{collections::HashMap, ops::Range};

pub struct Mention<'text> {
    pub identity: &'text str,
    pub range: Range<usize>,
}

pub fn valid_identity(identity: &str) -> bool {
    identity.len() == 64 && identity.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// Explicit identity tokens only. Code examples and escaped tokens never notify.
pub fn mentions(text: &str) -> Vec<Mention<'_>> {
    if !text.contains("<@") {
        return Vec::new();
    }
    use pulldown_cmark::{Event, Parser, Tag};
    let code_ranges: Vec<_> = Parser::new(text)
        .into_offset_iter()
        .filter_map(|(event, range)| {
            matches!(event, Event::Code(_) | Event::Start(Tag::CodeBlock(_))).then_some(range)
        })
        .collect();
    let mut found = Vec::new();
    let mut cursor = 0;
    while let Some(relative) = text[cursor..].find("<@") {
        let start = cursor + relative;
        let end = start + 67;
        cursor = start + 2;
        let Some(identity) = text.get(start + 2..end - 1) else {
            continue;
        };
        if text.as_bytes().get(end - 1) != Some(&b'>') || !valid_identity(identity) {
            continue;
        }
        let escapes = text[..start]
            .bytes()
            .rev()
            .take_while(|byte| *byte == b'\\')
            .count();
        if escapes % 2 != 0
            || code_ranges
                .iter()
                .any(|range| range.start < end && range.end > start)
        {
            continue;
        }
        found.push(Mention {
            identity,
            range: start..end,
        });
        cursor = end;
    }
    found
}

pub fn addresses(text: &str, identity: &str) -> bool {
    valid_identity(identity)
        && mentions(text)
            .iter()
            .any(|mention| mention.identity.eq_ignore_ascii_case(identity))
}

pub fn display_text(text: &str, names: &HashMap<String, String>) -> String {
    let mut output = String::new();
    let mut cursor = 0;
    for mention in mentions(text) {
        output.push_str(&text[cursor..mention.range.start]);
        output.push('@');
        let identity = mention.identity.to_ascii_lowercase();
        if let Some(name) = names.get(&identity) {
            output.push_str(name);
        } else {
            output.push_str(&identity[..8]);
            output.push('…');
            output.push_str(&identity[56..]);
        }
        cursor = mention.range.end;
    }
    output.push_str(&text[cursor..]);
    output
}
