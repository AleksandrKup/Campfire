use std::cell::Cell;

pub(crate) const DEFAULT_LANGUAGE: &str = "ru";

#[derive(Clone, Copy)]
pub(crate) struct Language {
    pub(crate) code: &'static str,
    #[cfg_attr(
        not(test),
        allow(
            dead_code,
            reason = "The generated catalog also supplies names to legacy localization fixtures"
        )
    )]
    pub(crate) name: &'static str,
}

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
    let index = LANGUAGES
        .iter()
        .position(|language| language.code == code)
        .unwrap_or_default();
    CURRENT.set(index);
}

pub(crate) fn current() -> usize {
    CURRENT.get()
}

#[cfg(test)]
pub(crate) fn selected_language() -> Language {
    LANGUAGES[current()]
}
