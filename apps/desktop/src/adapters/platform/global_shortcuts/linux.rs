use super::{ACTION_COUNT, Action, Binding, Preferences, key_label, matches_event, validated};
use crate::talk_shortcut::TalkShortcut;
use eframe::egui;
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState, hotkey::HotKey};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::cell::Cell;

#[path = "linux/portal.rs"]
mod portal;
#[path = "linux/x11_talk.rs"]
mod x11_talk;

pub(crate) struct Registration {
    manager: Option<GlobalHotKeyManager>,
    native: [Option<HotKey>; ACTION_COUNT],
    active: [Option<Binding>; ACTION_COUNT],
    pressed: Cell<[bool; ACTION_COUNT]>,
    previous: Option<(Preferences, Option<TalkShortcut>)>,
    context: egui::Context,
    portal: Option<portal::Registration>,
    portal_bound: [bool; portal::SLOT_COUNT],
    portal_down: [bool; portal::SLOT_COUNT],
    x11_talk: Option<x11_talk::Keyboard>,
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
            context: context.clone(),
            portal: None,
            portal_bound: [false; portal::SLOT_COUNT],
            portal_down: [false; portal::SLOT_COUNT],
            x11_talk: None,
            errors: Vec::new(),
        })
    }

    fn unregister(&mut self) {
        self.portal = None;
        self.portal_bound.fill(false);
        self.portal_down.fill(false);
        self.x11_talk = None;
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
        let (mut active, mut errors) = validated(preferences, talk);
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
        if self.manager.is_some() {
            if let Some(talk) = talk.filter(|talk| !matches!(talk.virtual_key, 0x05 | 0x06)) {
                match x11_talk::Keyboard::new(talk) {
                    Ok(keyboard) => self.x11_talk = Some(keyboard),
                    Err(error) => {
                        errors.push(format!("Глобальный Push-to-Talk недоступен: {error}"))
                    }
                }
            }
        } else {
            match portal::Registration::start(active, talk, self.context.clone()) {
                Ok(portal) => self.portal = portal,
                Err(error) => errors.push(format!("Не удалось открыть портал сочетаний: {error}")),
            }
        }
        self.active = active;
        self.errors = errors;
        self.previous = Some((preferences.clone(), talk));
    }

    pub fn global_talk_pressed(&self, shortcut: TalkShortcut) -> bool {
        self.previous
            .as_ref()
            .is_some_and(|(_, talk)| *talk == Some(shortcut))
            && (self
                .x11_talk
                .as_ref()
                .is_some_and(x11_talk::Keyboard::pressed)
                || (self.portal_bound[portal::TALK] && self.portal_down[portal::TALK]))
    }

    pub fn actions(&mut self, context: &egui::Context) -> Vec<Action> {
        let mut actions = Vec::new();
        if let Some(portal) = &self.portal {
            for event in portal.events.try_iter() {
                match event {
                    portal::Event::Bound(bound) => {
                        self.portal_bound = bound;
                        self.portal_down.fill(false);
                    }
                    portal::Event::Key { slot, down } => {
                        if down
                            && !self.portal_down[slot]
                            && let Some(action) = Action::ALL.get(slot)
                        {
                            actions.push(*action);
                        }
                        self.portal_down[slot] = down;
                    }
                    portal::Event::Unavailable => {
                        self.portal_bound.fill(false);
                        self.portal_down.fill(false);
                        self.errors.push("Портал глобальных сочетаний недоступен. Клавиши работают в окне Campfire.".into());
                    }
                }
            }
        }
        context.input_mut(|input| {
            input.events.retain(|event| {
                let Some(index) = self.active.iter().position(|binding| {
                    binding.is_some_and(|binding| matches_event(binding, event))
                }) else {
                    return true;
                };
                if self.manager.is_none()
                    && !self.portal_bound[index]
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
