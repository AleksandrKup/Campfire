use std::cell::Cell;

pub(crate) const DEFAULT_LANGUAGE: &str = "ru";

#[derive(Clone, Copy)]
pub(crate) struct Language {
    pub(crate) code: &'static str,
    pub(crate) name: &'static str,
}

macro_rules! render {
    ($text:literal) => { $text };
    ($text:literal, $($arguments:tt)+) => { format!($text, $($arguments)+) };
}
pub(crate) use render;

include!(concat!(env!("OUT_DIR"), "/localization.rs"));
pub(crate) use tr;

// Eframe draws the root and child viewports on the event-loop thread.
// Separate UI fixtures and background work keep the default language.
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

pub(crate) fn selected_language() -> Language {
    LANGUAGES[current()]
}
