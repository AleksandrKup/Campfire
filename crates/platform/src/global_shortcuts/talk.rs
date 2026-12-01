//! Read only the user's configured talk binding while their microphone is armed.
#[cfg(windows)]
use super::TalkShortcut;

#[cfg(windows)]
#[derive(Default)]
pub(crate) struct TalkInput;

#[cfg(windows)]
impl TalkInput {
    pub(crate) fn pressed(&mut self, shortcut: TalkShortcut) -> bool {
        let down = |key: u16| {
            // GetAsyncKeyState's high bit is the current state of this virtual key.
            unsafe {
                windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState(i32::from(key)) < 0
            }
        };
        down(shortcut.virtual_key)
            && (!shortcut.control || down(0x11))
            && (!shortcut.alt || down(0x12))
            && (!shortcut.shift || down(0x10))
    }
    pub(crate) fn release(&mut self) {}
}

#[cfg(target_os = "linux")]
mod linux {
    use super::super::{ACTION_COUNT, TalkShortcut, portal, x11_talk};

    enum Source {
        X11(Box<x11_talk::Keyboard>),
        Portal {
            registration: portal::Registration,
            down: bool,
        },
    }

    #[derive(Default)]
    pub(crate) struct TalkInput {
        shortcut: Option<TalkShortcut>,
        source: Option<Source>,
    }

    impl TalkInput {
        pub(crate) fn pressed(&mut self, shortcut: TalkShortcut) -> bool {
            if self.shortcut != Some(shortcut) {
                self.release();
                self.shortcut = Some(shortcut);
                self.source = if matches!(shortcut.virtual_key, 0x05 | 0x06) {
                    None
                } else if std::env::var_os("WAYLAND_DISPLAY").is_some() {
                    portal::Registration::start(
                        [None; ACTION_COUNT],
                        Some(shortcut),
                        std::sync::Arc::new(|| {}),
                    )
                    .ok()
                    .flatten()
                    .map(|registration| Source::Portal {
                        registration,
                        down: false,
                    })
                } else {
                    x11_talk::Keyboard::new(shortcut)
                        .ok()
                        .map(Box::new)
                        .map(Source::X11)
                };
            }
            match &mut self.source {
                Some(Source::X11(keyboard)) => keyboard.pressed(),
                Some(Source::Portal { registration, down }) => {
                    for event in registration.events.try_iter() {
                        match event {
                            portal::Event::Key {
                                slot: portal::TALK,
                                down: value,
                            } => *down = value,
                            portal::Event::Bound(slots) if !slots[portal::TALK] => *down = false,
                            portal::Event::Unavailable => *down = false,
                            _ => {}
                        }
                    }
                    *down
                }
                None => false,
            }
        }

        pub(crate) fn release(&mut self) {
            self.source = None;
            self.shortcut = None;
        }
    }
}

#[cfg(target_os = "linux")]
pub(crate) use linux::TalkInput;
