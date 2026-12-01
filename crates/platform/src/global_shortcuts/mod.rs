use campfire_application::desktop::{
    ShortcutStatus,
    shortcuts::{ACTION_COUNT, ShortcutIssue, validated},
};
use campfire_application::profile::preferences::GlobalShortcuts as Preferences;
pub(crate) use campfire_application::profile::preferences::ShortcutBinding as Binding;
use campfire_application::profile::preferences::TalkShortcut;
use std::sync::Arc;

#[cfg(windows)]
mod native;
#[cfg(target_os = "linux")]
#[path = "linux.rs"]
mod native;
mod talk;
pub(crate) use talk::TalkInput;
#[cfg(target_os = "linux")]
#[path = "linux/portal.rs"]
mod portal;
#[cfg(target_os = "linux")]
#[path = "linux/x11_talk.rs"]
mod x11_talk;
type Wakeup = Arc<dyn Fn() + Send + Sync>;

use campfire_application::profile::preferences::ShortcutAction as Action;

#[cfg(target_os = "linux")]
fn label(action: Action) -> &'static str {
    match action {
        Action::Mute => "Микрофон",
        Action::Deafen => "Весь звук",
        Action::Fullscreen => "Полный экран",
        Action::Chat => "Чат во время звонка",
        Action::Overlay => "Игровой оверлей",
    }
}

#[cfg(target_os = "linux")]
fn key_label(key: u16) -> String {
    if (0x70..=0x87).contains(&key) {
        format!("F{}", key - 0x6f)
    } else {
        char::from_u32(u32::from(key)).unwrap_or('?').to_string()
    }
}

// Native registrations belong to the thread receiving window events.
// The Iced daemon calls these functions through window::run.
thread_local! {
    static REGISTRATION: std::cell::RefCell<Option<native::Registration>> =
        const { std::cell::RefCell::new(None) };
}

pub(crate) fn configure_shortcuts(
    window: raw_window_handle::RawWindowHandle,
    preferences: &Preferences,
    talk: Option<TalkShortcut>,
    wakeup: Wakeup,
) -> ShortcutStatus {
    REGISTRATION.with_borrow_mut(|slot| {
        *slot = None;
        let (active, errors) = validated(preferences, talk);
        if active.iter().all(Option::is_none) {
            return ShortcutStatus {
                errors,
                ..ShortcutStatus::default()
            };
        }
        let mut registration = match native::Registration::new(window, wakeup) {
            Ok(registration) => registration,
            Err(error) => {
                return ShortcutStatus {
                    errors: vec![error],
                    ..ShortcutStatus::default()
                };
            }
        };
        registration.configure(preferences, talk);
        let status = status(&registration);
        *slot = Some(registration);
        status
    })
}

pub(crate) fn shortcut_events() -> (Vec<Action>, ShortcutStatus) {
    REGISTRATION.with_borrow_mut(|registration| {
        registration.as_mut().map_or_else(
            || (Vec::new(), ShortcutStatus::default()),
            |registration| (registration.actions(), status(registration)),
        )
    })
}

fn status(registration: &native::Registration) -> ShortcutStatus {
    ShortcutStatus {
        #[cfg(windows)]
        focused_fallback: [None; ACTION_COUNT],
        #[cfg(target_os = "linux")]
        focused_fallback: registration.focused_fallback(),
        #[cfg(windows)]
        errors: registration.errors.clone(),
        #[cfg(target_os = "linux")]
        errors: registration.errors().cloned().collect(),
    }
}
