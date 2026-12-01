use campfire_domain::chat::mentions::{addresses, display_text, mentions};
use std::collections::HashMap;

pub fn exact_identity_is_required_and_code_or_escaped_tokens_do_not_notify() {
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

pub fn display_uses_identity_lookup_and_preserves_code_examples() {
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
