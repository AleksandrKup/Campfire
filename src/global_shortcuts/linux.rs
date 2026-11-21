use super::{ACTION_COUNT, Action, Binding, Preferences, key_label};
use crate::talk_shortcut::TalkShortcut;
use eframe::egui;
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState, hotkey::HotKey};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::cell::Cell;

pub(crate) struct Registration {
    manager: Option<GlobalHotKeyManager>,
    native: [Option<HotKey>; ACTION_COUNT],
    active: [Option<Binding>; ACTION_COUNT],
    pressed: Cell<[bool; ACTION_COUNT]>,
    previous: Option<(Preferences, Option<TalkShortcut>)>,
    pub errors: Vec<String>,
}

impl Registration {
    pub fn new(window: &impl HasWindowHandle, context: &egui::Context) -> anyhow::Result<Self> {
        let manager = if matches!(
            window.window_handle()?.as_raw(),
            RawWindowHandle::Xlib(_) | RawWindowHandle::Xcb(_)
        ) {
            let manager = GlobalHotKeyManager::new()?;
            let context = context.clone();
            GlobalHotKeyEvent::set_event_handler(Some(move |event| {
                let _ = HOTKEYS
                    .get_or_init(|| {
                        let (sender, receiver) = std::sync::mpsc::channel();
                        (sender, std::sync::Mutex::new(receiver))
                    })
                    .0
                    .send(event);
                context.request_repaint();
            }));
            Some(manager)
        } else {
            None
        };
        Ok(Self {
            manager,
            native: [None; ACTION_COUNT],
            active: [None; ACTION_COUNT],
            pressed: Cell::default(),
            previous: None,
            errors: Vec::new(),
        })
    }

    fn unregister(&mut self) {
        if let Some(manager) = &self.manager {
            for hotkey in self.native.iter_mut().filter_map(Option::take) {
                let _ = manager.unregister(hotkey);
            }
            if let Some((_, events)) = HOTKEYS.get() {
                events.lock().unwrap().try_iter().for_each(drop);
            }
        }
        self.pressed.set([false; ACTION_COUNT]);
    }

    pub fn retry(&mut self) {
        self.previous = None;
    }

    pub fn configure(&mut self, preferences: &Preferences, talk: Option<TalkShortcut>) {
        if self
            .previous
            .as_ref()
            .is_some_and(|(old, shortcut)| old == preferences && *shortcut == talk)
        {
            return;
        }
        self.unregister();
        let (mut active, mut errors) = preferences.validated(talk);
        if let Some(manager) = &self.manager {
            for (index, binding) in active.iter_mut().enumerate() {
                let Some(selected) = *binding else { continue };
                match register(manager, selected) {
                    Ok(hotkey) => self.native[index] = Some(hotkey),
                    Err(error) => {
                        errors.push(format!("{}: {error}", Action::ALL[index].label()));
                        *binding = None;
                    }
                }
            }
        }
        self.active = active;
        self.errors = errors;
        self.previous = Some((preferences.clone(), talk));
    }

    pub fn actions(&self, context: &egui::Context) -> Vec<Action> {
        let mut actions = Vec::new();
        context.input_mut(|input| {
            input.events.retain(|event| {
                let Some(index) = self.active.iter().position(|binding| {
                    binding.is_some_and(|binding| binding.matches_event(event))
                }) else {
                    return true;
                };
                if self.manager.is_none()
                    && matches!(
                        event,
                        egui::Event::Key {
                            pressed: true,
                            repeat: false,
                            ..
                        }
                    )
                {
                    actions.push(Action::ALL[index]);
                }
                false
            });
        });
        if let Some((_, events)) = HOTKEYS.get() {
            let mut pressed = self.pressed.get();
            for event in events.lock().unwrap().try_iter() {
                let Some(index) = self
                    .native
                    .iter()
                    .position(|hotkey| hotkey.is_some_and(|hotkey| hotkey.id() == event.id()))
                else {
                    continue;
                };
                let down = event.state() == HotKeyState::Pressed;
                if down && !pressed[index] {
                    actions.push(Action::ALL[index]);
                }
                pressed[index] = down;
            }
            self.pressed.set(pressed);
        }
        actions
    }
}

type EventChannel = (
    std::sync::mpsc::Sender<GlobalHotKeyEvent>,
    std::sync::Mutex<std::sync::mpsc::Receiver<GlobalHotKeyEvent>>,
);

static HOTKEYS: std::sync::OnceLock<EventChannel> = std::sync::OnceLock::new();

fn register(manager: &GlobalHotKeyManager, binding: Binding) -> anyhow::Result<HotKey> {
    let key = key_label(binding.virtual_key);
    let name = format!(
        "{}{}{}{}",
        if binding.control { "Ctrl+" } else { "" },
        if binding.alt { "Alt+" } else { "" },
        if binding.shift { "Shift+" } else { "" },
        key
    );
    let shortcut = name.parse()?;
    manager.register(shortcut)?;
    Ok(shortcut)
}

impl Drop for Registration {
    fn drop(&mut self) {
        self.unregister();
    }
}
