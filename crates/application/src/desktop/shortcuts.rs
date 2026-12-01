use crate::profile::preferences::{
    GlobalShortcuts as Preferences, ShortcutAction as Action, ShortcutBinding as Binding,
    ShortcutEntry as Entry, TalkShortcut,
};

pub const ACTION_COUNT: usize = Action::ALL.len();

/// A validation or platform failure reported when installing global bindings.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ShortcutIssue {
    InvalidBinding(Action),
    ReservedForTalk(Action),
    DuplicateBinding(Action),
    RegistrationFailed(Action, String),
    NoNativeWindow,
    WindowHookUnavailable,
    BackendUnavailable(String),
    PortalStartFailed(String),
    PortalUnavailable,
    PortalIncomplete,
}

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
/// Returns enabled, nonconflicting bindings in the persistent action order.
pub fn validated(
    preferences: &Preferences,
    talk: Option<TalkShortcut>,
) -> ([Option<Binding>; ACTION_COUNT], Vec<ShortcutIssue>) {
    let mut active = [None; ACTION_COUNT];
    let mut errors = Vec::new();
    for (index, entry) in all_entries(preferences).enumerate() {
        if !entry.enabled {
            continue;
        }
        let reason = if !valid(entry.binding) {
            Some(ShortcutIssue::InvalidBinding(Action::ALL[index]))
        } else if talk.is_some_and(|talk| conflicts_with_talk(entry.binding, talk)) {
            Some(ShortcutIssue::ReservedForTalk(Action::ALL[index]))
        } else if all_entries(preferences)
            .enumerate()
            .any(|(other, candidate)| {
                other != index && candidate.enabled && candidate.binding == entry.binding
            })
        {
            Some(ShortcutIssue::DuplicateBinding(Action::ALL[index]))
        } else {
            None
        };
        if let Some(reason) = reason {
            errors.push(reason);
        } else {
            active[index] = Some(entry.binding);
        }
    }
    (active, errors)
}

#[cfg(test)]
mod tests;
