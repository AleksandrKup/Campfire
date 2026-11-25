//! Focused-window fallback for keyboard shortcuts and extra mouse buttons.
use super::Message;
use campfire_application::profile::preferences::TalkShortcut;
use iced::{
    Event, Subscription,
    keyboard::{self, Key, Modifiers, key::Named},
    mouse, window,
};

#[derive(Clone, Copy, Debug)]
pub(super) enum Input {
    Key {
        code: u16,
        down: bool,
        modifiers: Option<Modifiers>,
    },
    Modifiers(Modifiers),
    Release,
}

#[derive(Default)]
pub(super) struct FocusedTalk {
    binding: Option<TalkShortcut>,
    key_down: bool,
    modifiers: Modifiers,
}

impl FocusedTalk {
    pub(super) fn bind(&mut self, binding: Option<TalkShortcut>) -> bool {
        if self.binding == binding {
            return false;
        }
        self.binding = binding;
        self.key_down = false;
        self.modifiers = Modifiers::default();
        true
    }

    pub(super) fn update(&mut self, binding: TalkShortcut, input: Input) -> Option<TalkShortcut> {
        self.bind(Some(binding));
        match input {
            Input::Key {
                down, modifiers, ..
            } => {
                self.key_down = down;
                if let Some(modifiers) = modifiers {
                    self.modifiers = modifiers;
                }
            }
            Input::Modifiers(modifiers) => self.modifiers = modifiers,
            Input::Release => {
                self.key_down = false;
                self.modifiers = Modifiers::default();
            }
        }
        (self.key_down
            && (!binding.control || self.modifiers.control())
            && (!binding.shift || self.modifiers.shift())
            && (!binding.alt || self.modifiers.alt()))
        .then_some(binding)
    }
}

pub(super) fn subscription(binding: Option<TalkShortcut>) -> Subscription<Message> {
    let Some(binding) = binding else {
        return Subscription::none();
    };
    iced::event::listen_with(|event, _, _| match event {
        Event::Keyboard(keyboard::Event::KeyPressed {
            key,
            location,
            modifiers,
            repeat: false,
            ..
        }) => Some(Input::Key {
            code: virtual_key(key, location)?,
            down: true,
            modifiers: Some(modifiers),
        }),
        Event::Keyboard(keyboard::Event::KeyReleased {
            key,
            location,
            modifiers,
            ..
        }) => Some(Input::Key {
            code: virtual_key(key, location)?,
            down: false,
            modifiers: Some(modifiers),
        }),
        Event::Keyboard(keyboard::Event::ModifiersChanged(modifiers)) => {
            Some(Input::Modifiers(modifiers))
        }
        Event::Mouse(mouse::Event::ButtonPressed(button)) => Some(Input::Key {
            code: mouse_key(button)?,
            down: true,
            modifiers: None,
        }),
        Event::Mouse(mouse::Event::ButtonReleased(button)) => Some(Input::Key {
            code: mouse_key(button)?,
            down: false,
            modifiers: None,
        }),
        Event::Window(window::Event::Unfocused) => Some(Input::Release),
        _ => None,
    })
    .with(binding)
    .filter_map(|(binding, input)| {
        if matches!(input, Input::Key { code,.. } if code != binding.virtual_key) {
            return None;
        }
        Some(Message::TalkInput(binding, input))
    })
}

fn mouse_key(button: mouse::Button) -> Option<u16> {
    match button {
        mouse::Button::Back => Some(5),
        mouse::Button::Forward => Some(6),
        _ => None,
    }
}

fn virtual_key(key: Key, location: keyboard::Location) -> Option<u16> {
    match key {
        Key::Character(value) => {
            let [key] = value.as_bytes() else { return None };
            key.is_ascii_alphanumeric()
                .then(|| u16::from(key.to_ascii_uppercase()))
        }
        Key::Named(Named::Space) => Some(0x20),
        Key::Named(Named::Control) if location == keyboard::Location::Right => Some(0xa3),
        Key::Named(Named::Alt | Named::AltGraph) if location == keyboard::Location::Right => {
            Some(0xa5)
        }
        Key::Named(key) => [
            Named::F1,
            Named::F2,
            Named::F3,
            Named::F4,
            Named::F5,
            Named::F6,
            Named::F7,
            Named::F8,
            Named::F9,
            Named::F10,
            Named::F11,
            Named::F12,
        ]
        .iter()
        .position(|candidate| *candidate == key)
        .map(|index| 0x70 + index as u16),
        _ => None,
    }
}
