use std::cell::Cell;

pub(crate) const DEFAULT_LANGUAGE: &str = "ru";

macro_rules! render {
    ($text:literal) => { $text };
    ($text:literal, $($arguments:tt)+) => { format!($text, $($arguments)+) };
}
pub(crate) use render;

include!(concat!(env!("OUT_DIR"), "/localization.rs"));
pub(crate) use tr;

// Each event loop or background worker selects its own interface language.
thread_local! {
    static CURRENT: Cell<usize> = const { Cell::new(0) };
}

pub(crate) fn select(code: &str) {
    let index = LANGUAGE_CODES
        .iter()
        .position(|language| *language == code)
        .unwrap_or_default();
    CURRENT.set(index);
}

pub(crate) fn current() -> usize {
    CURRENT.get()
}

pub(crate) fn chat_media_caption(
    text: &str,
    kind: campfire_application::chat::MediaKind,
    name: &str,
) -> Option<String> {
    use campfire_application::chat::MediaKind;
    if !text.is_empty() && !campfire_networking::chat::media::is_legacy_fallback(text, kind, name) {
        return None;
    }
    let label = match kind {
        MediaKind::Emoji => tr!(emoji),
        MediaKind::Sticker => tr!(sticker),
    };
    Some(tr!(iced_chat_media_caption, label, name))
}
