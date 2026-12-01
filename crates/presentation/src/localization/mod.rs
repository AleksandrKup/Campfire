//! Localized Iced labels and captions used by the system dialogs.

mod desktop_copy;
pub use desktop_copy::DesktopCopy;
mod iced_copy;
mod room_notice;
mod settings_copy;
mod upnp;

pub use iced_copy::{main_window_copy, profile_copy};

use std::cell::Cell;

#[doc(hidden)]
#[macro_export]
macro_rules! __render_translation {
    ($text:literal) => { $text };
    ($text:literal, $($arguments:tt)+) => { format!($text, $($arguments)+) };
}

include!(concat!(env!("OUT_DIR"), "/localization.rs"));
pub use tr;

// Each event loop or background worker selects its own interface language.
thread_local! {
    static CURRENT: Cell<usize> = const { Cell::new(0) };
}

/// Sets the language for the current event loop or worker.
pub fn select(code: &str) {
    let index = LANGUAGE_CODES
        .iter()
        .position(|language| *language == code)
        .unwrap_or_default();
    CURRENT.set(index);
}

#[doc(hidden)]
pub fn current() -> usize {
    CURRENT.get()
}

/// Localizes an empty or legacy media caption.
pub fn chat_media_caption(
    text: &str,
    kind: campfire_application::chat::MediaKind,
    name: &str,
) -> Option<String> {
    use campfire_application::chat::MediaKind;
    if !text.is_empty() && !campfire_application::chat::is_legacy_fallback(text, kind, name) {
        return None;
    }
    let label = match kind {
        MediaKind::Emoji => tr!(emoji),
        MediaKind::Sticker => tr!(sticker),
    };
    Some(tr!(iced_chat_media_caption, label, name))
}
