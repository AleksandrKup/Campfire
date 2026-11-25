use crate::localization::tr;
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TalkShortcut {
    pub virtual_key: u16,
    pub control: bool,
    pub alt: bool,
    pub shift: bool,
    pub release_delay_milliseconds: u16,
}
impl Default for TalkShortcut {
    fn default() -> Self {
        Self {
            virtual_key: 0x77,
            control: false,
            alt: false,
            shift: false,
            release_delay_milliseconds: 0,
        }
    }
}
impl TalkShortcut {
    pub fn normalize(&mut self) {
        if !available_keys()
            .iter()
            .any(|(key, _)| *key == self.virtual_key)
            || (self.alt && matches!(self.virtual_key, 0x73 | 0x20))
        {
            self.virtual_key = 0x77;
        }
        self.release_delay_milliseconds = self.release_delay_milliseconds.min(500);
    }
    pub fn label(&self) -> String {
        let key = available_keys()
            .into_iter()
            .find(|(key, _)| *key == self.virtual_key)
            .map(|(_, label)| label)
            .unwrap_or_else(|| "F8".into());
        let mut parts = Vec::new();
        if self.control {
            parts.push("Ctrl".to_owned());
        }
        if self.alt {
            parts.push("Alt".to_owned());
        }
        if self.shift {
            parts.push("Shift".to_owned());
        }
        parts.push(key);
        parts.join(" + ")
    }
    fn pressed(&self, is_down: &impl Fn(u16) -> bool) -> bool {
        is_down(self.virtual_key)
            && (!self.control || is_down(0x11))
            && (!self.alt || is_down(0x12))
            && (!self.shift || is_down(0x10))
    }
}
pub fn available_keys() -> Vec<(u16, String)> {
    let mut keys: Vec<_> = (1..=12)
        .filter(|number| *number != 11)
        .map(|number| (0x6f + number, format!("F{number}")))
        .collect();
    keys.extend((b'A'..=b'Z').map(|letter| (u16::from(letter), char::from(letter).to_string())));
    keys.extend((b'0'..=b'9').map(|digit| (u16::from(digit), char::from(digit).to_string())));
    keys.extend(
        [
            (0x20, tr!(space)),
            (0xa3, tr!(right_ctrl)),
            (0xa5, tr!(right_alt)),
            (0x05, tr!(mouse_button_4)),
            (0x06, tr!(mouse_button_5)),
        ]
        .map(|(key, name)| (key, name.to_owned())),
    );
    #[cfg(target_os = "linux")]
    keys.retain(|(key, _)| !matches!(key, 0xa3 | 0xa5));
    keys
}
#[cfg(windows)]
pub fn is_key_down(virtual_key: u16, _: &eframe::egui::Context) -> bool {
    unsafe {
        windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState(i32::from(virtual_key)) < 0
    }
}

#[cfg(target_os = "linux")]
pub fn is_key_down(virtual_key: u16, context: &eframe::egui::Context) -> bool {
    use eframe::egui::{Key, PointerButton};
    context.input(|input| {
        if input.viewport().focused != Some(true) {
            return false;
        }
        match virtual_key {
            0x10 => input.modifiers.shift,
            0x11 => input.modifiers.ctrl,
            0x12 => input.modifiers.alt,
            0x05 => input.pointer.button_down(PointerButton::Extra1),
            0x06 => input.pointer.button_down(PointerButton::Extra2),
            0x20 => input.key_down(Key::Space),
            0x70..=0x7b => Key::from_name(&format!("F{}", virtual_key - 0x6f))
                .is_some_and(|key| input.key_down(key)),
            0x30..=0x39 | 0x41..=0x5a => {
                let name = char::from(virtual_key as u8).to_string();
                Key::from_name(&name).is_some_and(|key| input.key_down(key))
            }
            _ => false,
        }
    })
}
#[derive(Default)]
pub struct TalkGate {
    last_pressed: Option<Instant>,
    previous_shortcut: Option<TalkShortcut>,
}
impl TalkGate {
    /// Manual mute, disabling PTT and changing the binding clear any release
    /// tail, so an old press cannot open the microphone after reconfiguration.
    pub fn permits_transmission(
        &mut self,
        shortcut: TalkShortcut,
        enabled: bool,
        manually_muted: bool,
        now: Instant,
        is_down: impl Fn(u16) -> bool,
    ) -> bool {
        if self.previous_shortcut != Some(shortcut) {
            self.last_pressed = None;
            self.previous_shortcut = Some(shortcut);
        }
        if manually_muted || !enabled {
            self.last_pressed = None;
            return !manually_muted;
        }
        if shortcut.pressed(&is_down) {
            self.last_pressed = Some(now);
            return true;
        }
        self.last_pressed.is_some_and(|pressed| {
            now.saturating_duration_since(pressed)
                < Duration::from_millis(u64::from(shortcut.release_delay_milliseconds))
        })
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn modifiers_delay_and_manual_mute_do_not_leak_a_previous_press() {
        let shortcut = TalkShortcut {
            control: true,
            release_delay_milliseconds: 150,
            ..Default::default()
        };
        let start = Instant::now();
        let mut gate = TalkGate::default();
        assert!(!gate.permits_transmission(shortcut, true, false, start, |key| key == 0x77));
        assert!(
            gate.permits_transmission(shortcut, true, false, start, |key| key == 0x77
                || key == 0x11)
        );
        assert!(gate.permits_transmission(
            shortcut,
            true,
            false,
            start + Duration::from_millis(149),
            |_| false
        ));
        assert!(!gate.permits_transmission(
            shortcut,
            true,
            false,
            start + Duration::from_millis(150),
            |_| false
        ));
        assert!(gate.permits_transmission(shortcut, true, false, start, |_| true));
        assert!(!gate.permits_transmission(shortcut, true, true, start, |_| true));
        assert!(!gate.permits_transmission(shortcut, true, false, start, |_| false));
        assert!(gate.permits_transmission(shortcut, true, false, start, |_| true));
        let changed = TalkShortcut {
            virtual_key: 0x78,
            ..shortcut
        };
        assert!(!gate.permits_transmission(changed, true, false, start, |_| false));
        assert!(gate.permits_transmission(shortcut, true, false, start, |_| true));
        assert!(gate.permits_transmission(shortcut, false, false, start, |_| false));
        assert!(!gate.permits_transmission(shortcut, true, false, start, |_| false));
    }
    #[test]
    fn invalid_bindings_and_release_delay_are_bounded() {
        let mut shortcut = TalkShortcut {
            virtual_key: 0xffff,
            release_delay_milliseconds: u16::MAX,
            ..Default::default()
        };
        shortcut.normalize();
        assert_eq!(shortcut.virtual_key, 0x77);
        assert_eq!(shortcut.release_delay_milliseconds, 500);
        shortcut.virtual_key = 0x73;
        shortcut.alt = true;
        shortcut.normalize();
        assert_ne!(shortcut.virtual_key, 0x73);
        let restored: TalkShortcut =
            serde_json::from_slice(&serde_json::to_vec(&shortcut).unwrap()).unwrap();
        assert_eq!(restored, shortcut);
    }
}
