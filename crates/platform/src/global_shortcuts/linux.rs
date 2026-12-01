use super::{
    ACTION_COUNT, Action, Binding, Preferences, ShortcutIssue, TalkShortcut, Wakeup, key_label,
    validated,
};
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState, hotkey::HotKey};
use raw_window_handle::RawWindowHandle;
use std::cell::Cell;

use super::portal;

pub(crate) struct Registration {
    manager: Option<GlobalHotKeyManager>,
    native: [Option<HotKey>; ACTION_COUNT],
    active: [Option<Binding>; ACTION_COUNT],
    portal_error: Option<ShortcutIssue>,
    pressed: Cell<[bool; ACTION_COUNT]>,
    previous: Option<(Preferences, Option<TalkShortcut>)>,
    wakeup: Wakeup,
    portal: Option<portal::Registration>,
    portal_bound: [bool; portal::SLOT_COUNT],
    portal_down: [bool; portal::SLOT_COUNT],
    pub errors: Vec<ShortcutIssue>,
}

impl Registration {
    pub fn new(window: RawWindowHandle, wakeup: Wakeup) -> Result<Self, ShortcutIssue> {
        let manager = if matches!(window, RawWindowHandle::Xlib(_) | RawWindowHandle::Xcb(_)) {
            let manager = GlobalHotKeyManager::new().map_err(|error| {
                eprintln!("Global shortcuts: {error}");
                ShortcutIssue::BackendUnavailable
            })?;
            let wakeup = wakeup.clone();
            GlobalHotKeyEvent::set_event_handler(Some(move |event| {
                let _ = HOTKEYS
                    .get_or_init(|| {
                        let (sender, receiver) = std::sync::mpsc::sync_channel(64);
                        (sender, std::sync::Mutex::new(receiver))
                    })
                    .0
                    .try_send(event);
                wakeup();
            }));
            Some(manager)
        } else {
            None
        };
        Ok(Self {
            manager,
            native: [None; ACTION_COUNT],
            active: [None; ACTION_COUNT],
            portal_error: None,
            pressed: Cell::default(),
            previous: None,
            wakeup,
            portal: None,
            portal_bound: [false; portal::SLOT_COUNT],
            portal_down: [false; portal::SLOT_COUNT],
            errors: Vec::new(),
        })
    }

    fn unregister(&mut self) {
        self.portal = None;
        self.portal_error = None;
        self.portal_bound.fill(false);
        self.portal_down.fill(false);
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

    pub fn configure(
        &mut self,
        preferences: &Preferences,
        talk: Option<TalkShortcut>,
        labels: [&'static str; ACTION_COUNT],
    ) {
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
                        eprintln!(
                            "Registering global shortcut {:?}: {error}",
                            Action::ALL[index]
                        );
                        errors.push(ShortcutIssue::RegistrationFailed(Action::ALL[index]));
                        *binding = None;
                    }
                }
            }
        }
        if self.manager.is_none() {
            let shortcuts = active
                .into_iter()
                .enumerate()
                .filter_map(|(index, binding)| Some((index, labels[index], binding?)));
            match portal::Registration::start(shortcuts, self.wakeup.clone()) {
                Ok(portal) => self.portal = portal,
                Err(error) => {
                    eprintln!("Global shortcuts portal: {error:#}");
                    errors.push(ShortcutIssue::PortalStartFailed);
                }
            }
        }
        self.active = active;
        self.errors = errors;
        self.previous = Some((preferences.clone(), talk));
    }

    pub fn focused_fallback(&self) -> [Option<Binding>; ACTION_COUNT] {
        std::array::from_fn(|index| {
            if self.manager.is_none() && !self.portal_bound[index] {
                self.active[index]
            } else {
                None
            }
        })
    }

    pub fn errors(&self) -> impl Iterator<Item = &ShortcutIssue> {
        self.errors.iter().chain(self.portal_error.iter())
    }

    pub fn actions(&mut self) -> Vec<Action> {
        let mut actions = Vec::new();
        if let Some(portal) = &self.portal {
            for event in portal.events.try_iter() {
                match event {
                    portal::Event::Bound(bound) => {
                        self.portal_bound = bound;
                        self.portal_down.fill(false);
                        self.portal_error = self
                            .active
                            .iter()
                            .zip(bound)
                            .any(|(active, bound)| active.is_some() && !bound)
                            .then_some(ShortcutIssue::PortalIncomplete);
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
                        self.portal_error = Some(ShortcutIssue::PortalUnavailable);
                    }
                }
            }
        }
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
    std::sync::mpsc::SyncSender<GlobalHotKeyEvent>,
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
