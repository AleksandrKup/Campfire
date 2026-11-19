use crate::{
    talk_shortcut::TalkShortcut,
    ui::{settings as settings_ui, theme::MUTED},
};
use eframe::egui::{self, Event, Key, KeyboardShortcut, Modifiers, RichText};

const RIGHT_CONTROL_VIRTUAL_KEY: u16 = 0xa3;

#[derive(Clone, Copy)]
pub(crate) enum Shortcut {
    Settings,
    Search,
    Mute,
    Deafen,
    Fullscreen,
}

impl Shortcut {
    const ALL: [Self; 5] = [
        Self::Settings,
        Self::Search,
        Self::Mute,
        Self::Deafen,
        Self::Fullscreen,
    ];

    fn binding(self) -> KeyboardShortcut {
        let voice_modifiers = Modifiers::CTRL | Modifiers::SHIFT;
        match self {
            Self::Settings => KeyboardShortcut::new(Modifiers::CTRL, Key::Comma),
            Self::Search => KeyboardShortcut::new(Modifiers::CTRL, Key::F),
            Self::Mute => KeyboardShortcut::new(voice_modifiers, Key::M),
            Self::Deafen => KeyboardShortcut::new(voice_modifiers, Key::D),
            Self::Fullscreen => KeyboardShortcut::new(Modifiers::NONE, Key::F11),
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Settings => "Открыть настройки",
            Self::Search => "Поиск в истории комнаты",
            Self::Mute => "Включить или выключить микрофон",
            Self::Deafen => "Включить или выключить звук звонка",
            Self::Fullscreen => "Полноэкранный режим",
        }
    }

    fn reserved_for_talk(self, talk: TalkShortcut) -> bool {
        let modifiers = self.binding().modifiers;
        let overlaps = match (talk.virtual_key, self) {
            (RIGHT_CONTROL_VIRTUAL_KEY, _) => modifiers.ctrl,
            (key, Self::Search) => key == u16::from(b'F'),
            (key, Self::Mute) => key == u16::from(b'M'),
            (key, Self::Deafen) => key == u16::from(b'D'),
            _ => false,
        };
        overlaps
            && (!talk.control || modifiers.ctrl)
            && (!talk.alt || modifiers.alt)
            && (!talk.shift || modifiers.shift)
    }

    pub(crate) fn take(self, input: &mut egui::InputState, talk: Option<TalkShortcut>) -> bool {
        if !input.focused || talk.is_some_and(|talk| self.reserved_for_talk(talk)) {
            return false;
        }
        let binding = self.binding();
        let mut pressed = false;
        input.events.retain(|event| {
            if let Event::Key {
                key,
                physical_key,
                modifiers,
                pressed: true,
                repeat,
            } = event
                && physical_key.unwrap_or(*key) == binding.logical_key
                && modifiers.ctrl == binding.modifiers.ctrl
                && modifiers.shift == binding.modifiers.shift
                && modifiers.alt == binding.modifiers.alt
                && !modifiers.mac_cmd
            {
                pressed |= !repeat;
                return false;
            }
            true
        });
        pressed
    }
}

pub(crate) fn show(interface: &mut egui::Ui, talk: Option<TalkShortcut>) {
    settings_ui::section(interface, "Горячие клавиши", |interface| {
        for shortcut in Shortcut::ALL {
            settings_ui::row(interface, shortcut.label(), "", |interface, _| {
                let keys = interface.ctx().format_shortcut(&shortcut.binding());
                let reserved = talk.is_some_and(|talk| shortcut.reserved_for_talk(talk));
                interface
                    .label(RichText::new(keys).monospace().color(MUTED))
                    .on_hover_text(if reserved {
                        "Это сочетание использует Push-to-Talk"
                    } else {
                        "Действует в активном окне Campfire"
                    });
                if reserved {
                    interface.small("Занято Push-to-Talk");
                }
            });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key_press(key: Key, physical_key: Option<Key>, modifiers: Modifiers, repeat: bool) -> Event {
        Event::Key {
            key,
            physical_key,
            modifiers,
            pressed: true,
            repeat,
        }
    }

    #[test]
    fn uses_physical_keys_and_ignores_repeat_and_unrelated_chords() {
        let mut input = egui::InputState::default();
        input.focused = true;
        let chord = Modifiers::CTRL | Modifiers::SHIFT;
        input.events = vec![
            key_press(Key::M, Some(Key::M), chord, true),
            key_press(Key::M, Some(Key::M), chord | Modifiers::ALT, false),
        ];
        assert!(!Shortcut::Mute.take(&mut input, None));
        assert_eq!(input.events.len(), 1);
        input
            .events
            .push(key_press(Key::N, Some(Key::M), chord, false));
        assert!(Shortcut::Mute.take(&mut input, None));
        assert_eq!(input.events.len(), 1);
        input.focused = false;
        input
            .events
            .push(key_press(Key::F11, None, Modifiers::NONE, false));
        assert!(!Shortcut::Fullscreen.take(&mut input, None));
    }

    #[test]
    fn configured_push_to_talk_keeps_priority_for_the_same_chord() {
        let mut input = egui::InputState::default();
        input.focused = true;
        input.events.push(key_press(
            Key::M,
            None,
            Modifiers::CTRL | Modifiers::SHIFT,
            false,
        ));
        let talk = TalkShortcut {
            virtual_key: u16::from(b'M'),
            ..Default::default()
        };
        assert!(!Shortcut::Mute.take(&mut input, Some(talk)));
        assert_eq!(input.events.len(), 1);
        assert!(Shortcut::Mute.take(&mut input, Some(TalkShortcut { alt: true, ..talk })));
        let right_control = TalkShortcut {
            virtual_key: RIGHT_CONTROL_VIRTUAL_KEY,
            ..talk
        };
        assert!(Shortcut::Settings.reserved_for_talk(right_control));
        assert!(!Shortcut::Fullscreen.reserved_for_talk(right_control));
    }
}
