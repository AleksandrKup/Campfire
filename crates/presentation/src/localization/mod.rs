//! Localized Iced labels and captions used by the system dialogs.

mod desktop_copy;
pub(crate) use desktop_copy::shortcut_labels;
pub use desktop_copy::{DesktopCopy, tray_labels};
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

pub(crate) fn compact_counter(value: u64) -> String {
    let russian = LANGUAGE_CODES[current()] == "ru";
    let units = if russian {
        ["тыс.", "млн", "млрд", "трлн", "квадр.", "квинт."]
    } else {
        ["k", "M", "B", "T", "Qa", "Qi"]
    };
    for (index, suffix) in units.into_iter().enumerate().rev() {
        let divisor = 1_000_u64.pow(index as u32 + 1);
        if value >= divisor {
            let whole = value / divisor;
            let fraction = (value % divisor) / (divisor / 10);
            return if fraction == 0 {
                format!("{whole} {suffix}")
            } else {
                let decimal = if russian { ',' } else { '.' };
                format!("{whole}{decimal}{fraction} {suffix}")
            };
        }
    }
    value.to_string()
}

pub(crate) fn startup_notice(notice: campfire_application::profile::StartupNotice) -> &'static str {
    use campfire_application::profile::StartupNotice::*;
    match notice {
        SettingsRecovered => tr!(iced_settings_recovered),
        DefaultsAfterRecovery => tr!(iced_settings_defaults_after_recovery),
        ProfileRestored => tr!(iced_profile_restored),
        RestoreCancelled => tr!(iced_profile_restore_cancelled),
    }
}

pub(crate) fn startup_notice_in_language(
    notice: campfire_application::profile::StartupNotice,
    language: campfire_application::profile::Language,
) -> &'static str {
    let previous = current();
    select(language.code());
    let label = startup_notice(notice);
    CURRENT.set(previous);
    label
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
