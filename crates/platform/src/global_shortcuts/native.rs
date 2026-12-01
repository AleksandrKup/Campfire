use super::{
    ACTION_COUNT, Action, Binding, Preferences, ShortcutIssue, TalkShortcut, Wakeup, validated,
};
use raw_window_handle::RawWindowHandle;
use std::{cell::Cell, sync::mpsc};
use windows::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, WPARAM},
    UI::{
        Input::KeyboardAndMouse::{
            HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, RegisterHotKey,
            UnregisterHotKey,
        },
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::{WM_HOTKEY, WM_NCDESTROY},
    },
};

const SUBCLASS_ID: usize = 0x4341474c;
const FIRST_ID: i32 = 0x4300;

struct State {
    destroyed: Cell<bool>,
    active: Cell<[Option<Binding>; ACTION_COUNT]>,
    sender: mpsc::SyncSender<Action>,
    wakeup: Wakeup,
}

pub(crate) struct Registration {
    window: HWND,
    state: Box<State>,
    receiver: mpsc::Receiver<Action>,
    previous: Option<(Preferences, Option<TalkShortcut>)>,
    pub errors: Vec<ShortcutIssue>,
}
impl Registration {
    pub fn new(window: RawWindowHandle, wakeup: Wakeup) -> Result<Self, ShortcutIssue> {
        let RawWindowHandle::Win32(handle) = window else {
            return Err(ShortcutIssue::NoNativeWindow);
        };
        Self::for_window(HWND(handle.hwnd.get() as *mut _), wakeup)
    }
    fn for_window(window: HWND, wakeup: Wakeup) -> Result<Self, ShortcutIssue> {
        let (sender, receiver) = mpsc::sync_channel(32);
        let state = Box::new(State {
            destroyed: Cell::new(false),
            active: Cell::new([None; ACTION_COUNT]),
            sender,
            wakeup,
        });
        let reference = (&*state as *const State) as usize;
        if !unsafe { SetWindowSubclass(window, Some(callback), SUBCLASS_ID, reference) }.as_bool() {
            return Err(ShortcutIssue::WindowHookUnavailable);
        }
        Ok(Self {
            window,
            state,
            receiver,
            previous: None,
            errors: Vec::new(),
        })
    }
    fn unregister(&mut self) {
        for (index, binding) in self
            .state
            .active
            .replace([None; ACTION_COUNT])
            .into_iter()
            .enumerate()
        {
            if binding.is_some() {
                let _ = unsafe { UnregisterHotKey(Some(self.window), FIRST_ID + index as i32) };
            }
        }
        // Discard callbacks queued for the old configuration.
        self.receiver.try_iter().for_each(drop);
    }
    #[cfg(test)]
    pub fn retry(&mut self) {
        self.previous = None;
    }
    pub fn configure(&mut self, preferences: &Preferences, talk: Option<TalkShortcut>) {
        if self
            .previous
            .as_ref()
            .is_some_and(|(previous, previous_talk)| {
                previous == preferences && *previous_talk == talk
            })
        {
            return;
        }
        self.unregister();
        let (mut active, mut errors) = validated(preferences, talk);
        for (index, binding) in active.iter_mut().enumerate() {
            let Some(selected) = *binding else {
                continue;
            };
            if let Err(error) = unsafe {
                RegisterHotKey(
                    Some(self.window),
                    FIRST_ID + index as i32,
                    modifiers(selected) | MOD_NOREPEAT,
                    u32::from(selected.virtual_key),
                )
            } {
                eprintln!(
                    "Registering global shortcut {:?}: {error}",
                    Action::ALL[index]
                );
                errors.push(ShortcutIssue::RegistrationFailed(Action::ALL[index]));
                *binding = None;
            }
        }
        self.state.active.set(active);
        self.errors = errors;
        self.previous = Some((preferences.clone(), talk));
    }
    pub fn actions(&mut self) -> Vec<Action> {
        self.receiver.try_iter().collect()
    }
}
impl Drop for Registration {
    fn drop(&mut self) {
        if !self.state.destroyed.get() {
            self.unregister();
            unsafe {
                let _ = RemoveWindowSubclass(self.window, Some(callback), SUBCLASS_ID);
            }
        }
    }
}
fn modifiers(binding: Binding) -> HOT_KEY_MODIFIERS {
    let mut result = HOT_KEY_MODIFIERS(0);
    if binding.control {
        result |= MOD_CONTROL;
    }
    if binding.alt {
        result |= MOD_ALT;
    }
    if binding.shift {
        result |= MOD_SHIFT;
    }
    result
}
unsafe extern "system" fn callback(
    window: HWND,
    message: u32,
    word: WPARAM,
    parameter: LPARAM,
    _subclass: usize,
    reference: usize,
) -> LRESULT {
    let state = unsafe { &*(reference as *const State) };
    if message == WM_NCDESTROY {
        state.destroyed.set(true);
        unsafe {
            let _ = RemoveWindowSubclass(window, Some(callback), SUBCLASS_ID);
        }
    }
    if message == WM_HOTKEY
        && let Some(index) = word
            .0
            .checked_sub(FIRST_ID as usize)
            .filter(|index| *index < ACTION_COUNT)
    {
        if let Some(binding) = state.active.get()[index]
            && ((parameter.0 as u32 >> 16) as u16 == binding.virtual_key)
            && (parameter.0 as u32 & 0xffff) == modifiers(binding).0
            && state.sender.try_send(Action::ALL[index]).is_ok()
        {
            (state.wakeup)();
        }
        return LRESULT(0);
    }
    unsafe { DefSubclassProc(window, message, word, parameter) }
}

#[cfg(test)]
mod tests;
