//! Mention tokens shared by drafts, chat rendering and notification delivery.

use super::MAX_CHAT_MESSAGE_BYTES;
use std::{collections::HashMap, ops::Range};

pub struct Mention<'text> {
    pub identity: &'text str,
    pub range: Range<usize>,
}

impl Mention<'_> {
    pub fn label(&self, name: Option<&str>) -> String {
        if let Some(name) = name {
            format!("@{name}")
        } else {
            let identity = self.identity.to_ascii_lowercase();
            format!("@{}…{}", &identity[..8], &identity[56..])
        }
    }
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
        let identity = mention.identity.to_ascii_lowercase();
        output.push_str(&mention.label(names.get(&identity).map(String::as_str)));
        cursor = mention.range.end;
    }
    output.push_str(&text[cursor..]);
    output
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InsertError {
    InvalidIdentity,
    InvalidSelection,
    MessageTooLong,
}

/// Replace a UTF-8 selection and return the new cursor position in bytes.
/// The editor converts its native cursor coordinates at the presentation boundary.
pub fn insert(
    draft: &mut String,
    selection: Range<usize>,
    identity: &str,
) -> Result<usize, InsertError> {
    if !valid_identity(identity) {
        return Err(InsertError::InvalidIdentity);
    }
    if draft.get(selection.clone()).is_none() {
        return Err(InsertError::InvalidSelection);
    }
    let prefix = if draft[..selection.start]
        .chars()
        .next_back()
        .is_some_and(|character| !character.is_whitespace())
    {
        " "
    } else {
        ""
    };
    let suffix = if draft[selection.end..]
        .chars()
        .next()
        .is_none_or(|character| !character.is_whitespace())
    {
        " "
    } else {
        ""
    };
    let inserted_bytes = prefix.len() + 3 + identity.len() + suffix.len();
    if draft.len() - selection.len() + inserted_bytes > MAX_CHAT_MESSAGE_BYTES {
        return Err(InsertError::MessageTooLong);
    }
    let token = format!("{prefix}<@{}>{suffix}", identity.to_ascii_lowercase());
    let cursor = selection.start + inserted_bytes;
    draft.replace_range(selection, &token);
    Ok(cursor)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn insertion_replaces_the_selected_utf8_and_keeps_the_draft_on_failure() {
        let identity = "AB".repeat(32);
        let mut draft = "Привет 👩‍💻 мир".to_owned();
        let start = "Привет ".len();
        assert_eq!(
            insert(&mut draft, start..start + "👩‍💻".len(), &identity),
            Ok(start + 67)
        );
        assert_eq!(draft, format!("Привет <@{}> мир", identity.to_lowercase()));
        let previous = draft.clone();
        assert_eq!(
            insert(&mut draft, 1..2, &identity),
            Err(InsertError::InvalidSelection)
        );
        assert_eq!(draft, previous);

        let mut draft = "я".repeat(MAX_CHAT_MESSAGE_BYTES / 2);
        assert_eq!(
            insert(&mut draft, 0..0, &identity),
            Err(InsertError::MessageTooLong)
        );
        assert_eq!(draft.len(), MAX_CHAT_MESSAGE_BYTES);
    }
}
