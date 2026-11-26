pub(crate) use campfire_application::profile::preferences::ShortcutBinding as Binding;
use campfire_application::profile::preferences::TalkShortcut;
use campfire_application::profile::preferences::{
    GlobalShortcuts as Preferences, ShortcutEntry as Entry,
};
use campfire_presentation::ShortcutStatus;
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
#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Action {
    Mute,
    Deafen,
    Fullscreen,
    Chat,
    Overlay,
}
impl Action {
    pub const ALL: [Self; 5] = [
        Self::Mute,
        Self::Deafen,
        Self::Fullscreen,
        Self::Chat,
        Self::Overlay,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Self::Mute => "Микрофон",
            Self::Deafen => "Весь звук",
            Self::Fullscreen => "Полный экран",
            Self::Chat => "Чат во время звонка",
            Self::Overlay => "Игровой оверлей",
        }
    }
}

const ACTION_COUNT: usize = Action::ALL.len();
const OVERLAY_SLOT: usize = Action::Overlay as usize;

fn valid(binding: Binding) -> bool {
    let function = (0x70..=0x87).contains(&binding.virtual_key) && binding.virtual_key != 0x7b;
    let printable = (0x41..=0x5a).contains(&binding.virtual_key)
        || (0x30..=0x39).contains(&binding.virtual_key);
    (function || (printable && (binding.control || binding.alt)))
        && !(binding.alt && binding.virtual_key == 0x73)
}
fn conflicts_with_talk(binding: Binding, talk: TalkShortcut) -> bool {
    let same_key = talk.virtual_key == binding.virtual_key
        || (talk.virtual_key == 0xa3 && binding.control)
        || (talk.virtual_key == 0xa5 && binding.alt);
    same_key
        && (!talk.control || binding.control)
        && (!talk.alt || binding.alt)
        && (!talk.shift || binding.shift)
}
fn all_entries(preferences: &Preferences) -> impl Iterator<Item = &Entry> {
    preferences
        .entries
        .iter()
        .chain(std::iter::once(&preferences.overlay))
}
fn validated(
    preferences: &Preferences,
    talk: Option<TalkShortcut>,
) -> ([Option<Binding>; ACTION_COUNT], Vec<String>) {
    let mut active = [None; ACTION_COUNT];
    let mut errors = Vec::new();
    for (index, entry) in all_entries(preferences).enumerate() {
        if !entry.enabled {
            continue;
        }
        let reason = if !valid(entry.binding) {
            Some("недопустимое сочетание")
        } else if talk.is_some_and(|talk| conflicts_with_talk(entry.binding, talk)) {
            Some("занято Push-to-Talk")
        } else if all_entries(preferences)
            .enumerate()
            .any(|(other, candidate)| {
                other != index && candidate.enabled && candidate.binding == entry.binding
            })
        {
            Some("совпадает с другим действием")
        } else {
            None
        };
        if let Some(reason) = reason {
            errors.push(format!("{}: {reason}", Action::ALL[index].label()));
        } else {
            active[index] = Some(entry.binding);
        }
    }
    (active, errors)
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
    static OVERLAY_REGISTRATION: std::cell::RefCell<Option<native::Registration>> =
        const { std::cell::RefCell::new(None) };
}

pub(crate) fn configure_overlay(
    window: raw_window_handle::RawWindowHandle,
    preferences: &Preferences,
    talk: Option<TalkShortcut>,
    wakeup: Wakeup,
) -> ShortcutStatus {
    OVERLAY_REGISTRATION.with_borrow_mut(|slot| {
        *slot = None;
        if !preferences.overlay.enabled {
            return ShortcutStatus::default();
        }

        let (active, errors) = validated(preferences, talk);
        if active[OVERLAY_SLOT].is_none() {
            return ShortcutStatus {
                error: errors.into_iter().last(),
                ..ShortcutStatus::default()
            };
        }

        let mut registration = match native::Registration::new(window, wakeup) {
            Ok(registration) => registration,
            Err(error) => {
                return ShortcutStatus {
                    error: Some(error.to_string()),
                    ..ShortcutStatus::default()
                };
            }
        };
        // Keep the other four saved bindings available for conflict detection.
        // Their actions have their own migration to Iced.
        registration.configure(
            &Preferences {
                overlay: preferences.overlay,
                ..Preferences::default()
            },
            talk,
        );
        let status = status(&registration);
        *slot = Some(registration);
        status
    })
}

pub(crate) fn overlay_events() -> (bool, ShortcutStatus) {
    OVERLAY_REGISTRATION.with_borrow_mut(|registration| {
        registration
            .as_mut()
            .map_or((false, ShortcutStatus::default()), |registration| {
                let toggled = registration.actions().len() % 2 == 1;
                (toggled, status(registration))
            })
    })
}

fn status(registration: &native::Registration) -> ShortcutStatus {
    ShortcutStatus {
        #[cfg(windows)]
        focused_fallback: false,
        #[cfg(target_os = "linux")]
        focused_fallback: registration.focused_fallback(),
        error: registration.errors.first().cloned(),
    }
}
