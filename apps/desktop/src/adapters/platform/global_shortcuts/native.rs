use super::{ACTION_COUNT, Action, Binding, Preferences, matches_event, validated};
use crate::talk_shortcut::TalkShortcut;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{cell::Cell, sync::mpsc};
use windows::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, WPARAM},
    UI::{
        Input::KeyboardAndMouse::{
            GetKeyState, HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT,
            RegisterHotKey, UnregisterHotKey, VK_CONTROL, VK_MENU, VK_V,
        },
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::{WM_HOTKEY, WM_KEYDOWN},
    },
};

const SUBCLASS_ID: usize = 0x4341474c;
const FIRST_ID: i32 = 0x4300;

struct State {
    active: Cell<[Option<Binding>; ACTION_COUNT]>,
    sender: mpsc::Sender<Action>,
    context: eframe::egui::Context,
    paste_pressed: Cell<bool>,
}

pub(crate) struct Registration {
    window: HWND,
    state: Box<State>,
    receiver: mpsc::Receiver<Action>,
    previous: Option<(Preferences, Option<TalkShortcut>)>,
    pub errors: Vec<String>,
}
impl Registration {
    #[cfg(test)]
    pub(crate) fn is_visible(&self) -> bool {
        unsafe { windows::Win32::UI::WindowsAndMessaging::IsWindowVisible(self.window).as_bool() }
    }

    #[cfg(test)]
    pub(crate) fn post_synthetic_action(&self, action: Action) -> anyhow::Result<()> {
        let index = Action::ALL
            .iter()
            .position(|candidate| *candidate == action)
            .unwrap();
        let binding = self.state.active.get()[index]
            .ok_or_else(|| anyhow::anyhow!("Synthetic action is not registered"))?;
        let parameter =
            LPARAM(((u32::from(binding.virtual_key) << 16) | modifiers(binding).0) as isize);
        unsafe {
            windows::Win32::UI::WindowsAndMessaging::PostMessageW(
                Some(self.window),
                WM_HOTKEY,
                WPARAM((FIRST_ID + index as i32) as usize),
                parameter,
            )
        }?;
        Ok(())
    }

    pub fn new(
        window: &impl HasWindowHandle,
        context: &eframe::egui::Context,
    ) -> anyhow::Result<Self> {
        let RawWindowHandle::Win32(handle) = window.window_handle()?.as_raw() else {
            anyhow::bail!("Нет окна Windows для глобальных клавиш");
        };
        Self::for_window(HWND(handle.hwnd.get() as *mut _), context)
    }
    fn for_window(window: HWND, context: &eframe::egui::Context) -> anyhow::Result<Self> {
        let (sender, receiver) = mpsc::channel();
        let state = Box::new(State {
            active: Cell::new([None; ACTION_COUNT]),
            sender,
            context: context.clone(),
            paste_pressed: Cell::new(false),
        });
        let reference = (&*state as *const State) as usize;
        anyhow::ensure!(
            unsafe { SetWindowSubclass(window, Some(callback), SUBCLASS_ID, reference) }.as_bool(),
            "Не удалось подключить глобальные клавиши"
        );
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
                errors.push(format!(
                    "{}: Windows не зарегистрировала сочетание (занято или недоступно): {error}",
                    Action::ALL[index].label()
                ));
                *binding = None;
            }
        }
        self.state.active.set(active);
        self.errors = errors;
        self.previous = Some((preferences.clone(), talk));
    }
    pub fn actions(&self, context: &eframe::egui::Context) -> Vec<Action> {
        let bindings = self.state.active.get();
        // A native registered chord must not also trigger a focused-window action.
        context.input_mut(|input| {
            input.events.retain(|event| {
                !bindings
                    .iter()
                    .flatten()
                    .any(|&binding| matches_event(binding, event))
            })
        });
        self.receiver.try_iter().collect()
    }
    pub(crate) fn take_paste_press(&self) -> bool {
        self.state.paste_pressed.replace(false)
    }
}
impl Drop for Registration {
    fn drop(&mut self) {
        self.unregister();
        unsafe {
            let _ = RemoveWindowSubclass(self.window, Some(callback), SUBCLASS_ID);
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
    if message == WM_KEYDOWN
        && word.0 == usize::from(VK_V.0)
        && parameter.0 & (1 << 30) == 0
        && unsafe { GetKeyState(i32::from(VK_CONTROL.0)) } < 0
        && unsafe { GetKeyState(i32::from(VK_MENU.0)) } >= 0
    {
        // egui-winit only emits a paste event when clipboard text exists.
        // Keep the native text path intact and let the focused composer handle images.
        state.paste_pressed.set(true);
        state.context.request_repaint();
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
        {
            let _ = state.sender.send(Action::ALL[index]);
            state.context.request_repaint();
        }
        return LRESULT(0);
    }
    unsafe { DefSubclassProc(window, message, word, parameter) }
}

#[cfg(test)]
mod tests;
