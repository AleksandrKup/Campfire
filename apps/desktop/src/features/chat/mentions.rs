use campfire_session::chat::mentions::{addresses, display_text, mentions, valid_identity};
use std::{collections::HashMap, ops::Range};

/// The selection uses character offsets and the message limit uses bytes.
#[cfg(test)]
pub(crate) fn insert(
    draft: &mut String,
    selection: Range<usize>,
    identity: &str,
    maximum_bytes: usize,
) -> anyhow::Result<usize> {
    anyhow::ensure!(valid_identity(identity), "Неверный ключ участника");
    let count = draft.chars().count();
    anyhow::ensure!(
        selection.start <= selection.end && selection.end <= count,
        "Положение курсора изменилось"
    );
    let start = draft
        .char_indices()
        .nth(selection.start)
        .map_or(draft.len(), |(offset, _)| offset);
    let end = draft
        .char_indices()
        .nth(selection.end)
        .map_or(draft.len(), |(offset, _)| offset);
    let prefix = if draft[..start]
        .chars()
        .next_back()
        .is_some_and(|character| !character.is_whitespace())
    {
        " "
    } else {
        ""
    };
    let suffix = if draft[end..]
        .chars()
        .next()
        .is_none_or(|character| !character.is_whitespace())
    {
        " "
    } else {
        ""
    };
    let token = format!("{prefix}<@{}>{suffix}", identity.to_ascii_lowercase());
    anyhow::ensure!(
        draft.len() - (end - start) + token.len() <= maximum_bytes,
        "В сообщении недостаточно места для упоминания"
    );
    let cursor = selection.start + token.chars().count();
    draft.replace_range(start..end, &token);
    Ok(cursor)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_identity_is_required_and_code_or_escaped_tokens_do_not_notify() {
        let identity = "ab".repeat(32);
        let token = format!("<@{identity}>");
        assert!(addresses(&format!("Привет {token}! {token}"), &identity));
        assert!(!addresses("@Друг", &identity));
        assert!(!addresses(&token, &"cd".repeat(32)));
        for text in [
            format!("`{token}`"),
            format!("```text\n{token}\n```"),
            format!("    {token}\n"),
            format!("\\{token}"),
        ] {
            assert!(!addresses(&text, &identity), "{text}");
        }
        assert!(addresses(&format!("`example` {token}"), &identity));
        assert!(!addresses(&format!("<@{}>", "🔥".repeat(16)), &identity));
    }

    #[test]
    fn unicode_selection_and_byte_limit_do_not_corrupt_drafts() {
        let identity = "ab".repeat(32);
        let mut draft = "Привет 🔥 мир".to_owned();
        let cursor = insert(&mut draft, 7..8, &identity, 200).unwrap();
        assert_eq!(draft, format!("Привет <@{identity}> мир"));
        assert_eq!(cursor, 74);
        let before = draft.clone();
        assert!(insert(&mut draft, 0..0, &identity, before.len()).is_err());
        assert_eq!(draft, before);
        assert!(insert(&mut draft, 999..1000, &identity, 1000).is_err());
    }

    #[test]
    fn display_uses_identity_lookup_and_preserves_code_examples() {
        let first = "ab".repeat(32);
        let second = "cd".repeat(32);
        let names = HashMap::from([
            (first.clone(), "Игрок".into()),
            (second.clone(), "Игрок".into()),
        ]);
        let text = format!("<@{first}> `<@{second}>`");
        assert_eq!(display_text(&text, &names), format!("@Игрок `<@{second}>`"));
        assert_eq!(mentions(&text).len(), 1);
    }
}
