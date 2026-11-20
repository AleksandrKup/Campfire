use crate::{
    talk_shortcut::TalkShortcut,
    ui::{interface_scale::InterfaceScale, settings as settings_ui, theme::muted_text_color},
};
use eframe::egui::{self, Event, Key, KeyboardShortcut, Modifiers, RichText};

const RIGHT_CONTROL_VIRTUAL_KEY: u16 = 0xa3;

#[derive(Clone, Copy)]
pub(crate) enum Shortcut {
    Settings,
    Search,
    SearchAll,
    SaveEditedMessage,
    NextPanel,
    PreviousPanel,
    ContextMenu,
    Mute,
    Deafen,
    Fullscreen,
    ZoomIn,
    ZoomOut,
    ZoomReset,
}

impl Shortcut {
    const ALL: [Self; 13] = [
        Self::Settings,
        Self::Search,
        Self::SearchAll,
        Self::SaveEditedMessage,
        Self::NextPanel,
        Self::PreviousPanel,
        Self::ContextMenu,
        Self::Mute,
        Self::Deafen,
        Self::Fullscreen,
        Self::ZoomIn,
        Self::ZoomOut,
        Self::ZoomReset,
    ];

    fn binding(self) -> KeyboardShortcut {
        let voice_modifiers = Modifiers::CTRL | Modifiers::SHIFT;
        match self {
            Self::Settings => KeyboardShortcut::new(Modifiers::CTRL, Key::Comma),
            Self::Search => KeyboardShortcut::new(Modifiers::CTRL, Key::F),
            Self::SearchAll => KeyboardShortcut::new(Modifiers::CTRL | Modifiers::SHIFT, Key::F),
            Self::SaveEditedMessage => KeyboardShortcut::new(Modifiers::CTRL, Key::Enter),
            Self::NextPanel => KeyboardShortcut::new(Modifiers::NONE, Key::F6),
            Self::PreviousPanel => KeyboardShortcut::new(Modifiers::SHIFT, Key::F6),
            Self::ContextMenu => KeyboardShortcut::new(Modifiers::SHIFT, Key::F10),
            Self::Mute => KeyboardShortcut::new(voice_modifiers, Key::M),
            Self::Deafen => KeyboardShortcut::new(voice_modifiers, Key::D),
            Self::Fullscreen => KeyboardShortcut::new(Modifiers::NONE, Key::F11),
            Self::ZoomIn => KeyboardShortcut::new(Modifiers::CTRL, Key::Plus),
            Self::ZoomOut => KeyboardShortcut::new(Modifiers::CTRL, Key::Minus),
            Self::ZoomReset => KeyboardShortcut::new(Modifiers::CTRL, Key::Num0),
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Settings => "Открыть настройки",
            Self::Search => "Поиск в истории комнаты",
            Self::SearchAll => "Поиск по всем комнатам",
            Self::SaveEditedMessage => "Сохранить изменённое сообщение",
            Self::NextPanel => "Перейти к следующей панели",
            Self::PreviousPanel => "Перейти к предыдущей панели",
            Self::ContextMenu => "Открыть меню действий выбранного элемента",
            Self::Mute => "Включить или выключить микрофон",
            Self::Deafen => "Включить или выключить звук звонка",
            Self::Fullscreen => "Полноэкранный режим",
            Self::ZoomIn => "Увеличить масштаб",
            Self::ZoomOut => "Уменьшить масштаб",
            Self::ZoomReset => "Сбросить масштаб",
        }
    }

    fn reserved_for_talk(self, talk: TalkShortcut, modifiers: Modifiers) -> bool {
        let overlaps = match (talk.virtual_key, self) {
            (RIGHT_CONTROL_VIRTUAL_KEY, _) => modifiers.ctrl,
            (key, Self::Search | Self::SearchAll) => key == u16::from(b'F'),
            (key, Self::SaveEditedMessage) => key == 0x0d,
            (key, Self::NextPanel | Self::PreviousPanel) => key == 0x75,
            (key, Self::ContextMenu) => key == 0x79,
            (key, Self::Mute) => key == u16::from(b'M'),
            (key, Self::Deafen) => key == u16::from(b'D'),
            (key, Self::ZoomReset) => key == u16::from(b'0'),
            _ => false,
        };
        overlaps
            && (!talk.control || modifiers.ctrl)
            && (!talk.alt || modifiers.alt)
            && (!talk.shift || modifiers.shift)
    }

    pub(crate) fn take(self, input: &mut egui::InputState, talk: Option<TalkShortcut>) -> bool {
        if !input.focused {
            return false;
        }
        let mut pressed = false;
        input.events.retain(|event| {
            if let Event::Key {
                key,
                physical_key,
                modifiers,
                pressed: true,
                repeat,
            } = event
                && self.matches(physical_key.unwrap_or(*key), *modifiers)
                && !talk.is_some_and(|talk| self.reserved_for_talk(talk, *modifiers))
            {
                pressed |= !repeat;
                return false;
            }
            true
        });
        pressed
    }

    fn matches(self, key: Key, modifiers: Modifiers) -> bool {
        if matches!(self, Self::ZoomIn) && matches!(key, Key::Plus | Key::Equals) {
            return modifiers.ctrl && !modifiers.alt && !modifiers.mac_cmd;
        }
        let binding = self.binding();
        key == binding.logical_key
            && modifiers.ctrl == binding.modifiers.ctrl
            && modifiers.shift == binding.modifiers.shift
            && modifiers.alt == binding.modifiers.alt
            && !modifiers.mac_cmd
    }
}

pub(crate) fn interface_scale(
    input: &mut egui::InputState,
    talk: Option<TalkShortcut>,
    current: InterfaceScale,
) -> InterfaceScale {
    if Shortcut::ZoomReset.take(input, talk) {
        return InterfaceScale::default();
    }
    match (
        Shortcut::ZoomIn.take(input, talk),
        Shortcut::ZoomOut.take(input, talk),
    ) {
        (true, false) => current.increased(),
        (false, true) => current.decreased(),
        _ => current,
    }
}

pub(crate) fn show(interface: &mut egui::Ui, talk: Option<TalkShortcut>) {
    settings_ui::section(interface, "Горячие клавиши", |interface| {
        for shortcut in Shortcut::ALL {
            settings_ui::row(interface, shortcut.label(), "", |interface, _| {
                let binding = shortcut.binding();
                let keys = interface.ctx().format_shortcut(&binding);
                let reserved =
                    talk.is_some_and(|talk| shortcut.reserved_for_talk(talk, binding.modifiers));
                interface
                    .label(RichText::new(keys).monospace().color(muted_text_color()))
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
    #[test]
    fn saving_an_edit_keeps_talk_priority_and_does_not_repeat_or_run_without_focus() {
        let mut input = egui::InputState::default();
        input.focused = true;
        input
            .events
            .push(key_press(Key::Enter, None, Modifiers::CTRL, false));
        let talk = TalkShortcut {
            virtual_key: 0x0d,
            control: true,
            ..Default::default()
        };
        assert!(!Shortcut::SaveEditedMessage.take(&mut input, Some(talk)));
        assert_eq!(input.events.len(), 1);
        assert!(Shortcut::SaveEditedMessage.take(&mut input, None));
        input
            .events
            .push(key_press(Key::Enter, None, Modifiers::CTRL, true));
        assert!(!Shortcut::SaveEditedMessage.take(&mut input, None));
        input.focused = false;
        input
            .events
            .push(key_press(Key::Enter, None, Modifiers::CTRL, false));
        assert!(!Shortcut::SaveEditedMessage.take(&mut input, None));
    }
    #[test]
    fn all_room_search_has_a_separate_chord_and_keeps_push_to_talk_priority() {
        let mut input = egui::InputState::default();
        input.focused = true;
        input.events.push(key_press(
            Key::F,
            None,
            Modifiers::CTRL | Modifiers::SHIFT,
            false,
        ));
        let talk = TalkShortcut {
            virtual_key: u16::from(b'F'),
            ..Default::default()
        };
        assert!(!Shortcut::SearchAll.take(&mut input, Some(talk)));
        assert_eq!(input.events.len(), 1);
        assert!(Shortcut::SearchAll.take(&mut input, None));
        input
            .events
            .push(key_press(Key::F, None, Modifiers::CTRL, false));
        assert!(!Shortcut::SearchAll.take(&mut input, None));
        assert!(Shortcut::Search.take(&mut input, None));
    }

    #[test]
    fn panel_navigation_and_menu_respect_push_to_talk_bindings() {
        for (shortcut, key, modifiers, virtual_key) in [
            (Shortcut::NextPanel, Key::F6, Modifiers::NONE, 0x75),
            (Shortcut::PreviousPanel, Key::F6, Modifiers::SHIFT, 0x75),
            (Shortcut::ContextMenu, Key::F10, Modifiers::SHIFT, 0x79),
        ] {
            let mut input = egui::InputState::default();
            input.focused = true;
            let talk = TalkShortcut {
                virtual_key,
                ..Default::default()
            };
            input.events.push(key_press(key, None, modifiers, false));
            assert!(!shortcut.take(&mut input, Some(talk)));
            assert!(shortcut.take(&mut input, None));
        }
    }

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
        assert!(Shortcut::Settings.reserved_for_talk(right_control, Modifiers::CTRL));
        assert!(!Shortcut::Fullscreen.reserved_for_talk(right_control, Modifiers::NONE));
    }

    #[test]
    fn zoom_keeps_saved_scale_when_push_to_talk_reserves_the_chord() {
        let scale = serde_json::from_str("125").unwrap();
        for (key, modifiers, talk) in [
            (
                Key::Num0,
                Modifiers::CTRL,
                TalkShortcut {
                    virtual_key: u16::from(b'0'),
                    ..Default::default()
                },
            ),
            (
                Key::Num0,
                Modifiers::CTRL,
                TalkShortcut {
                    virtual_key: u16::from(b'0'),
                    control: true,
                    ..Default::default()
                },
            ),
            (
                Key::Minus,
                Modifiers::CTRL,
                TalkShortcut {
                    virtual_key: RIGHT_CONTROL_VIRTUAL_KEY,
                    ..Default::default()
                },
            ),
            (
                Key::Equals,
                Modifiers::CTRL | Modifiers::SHIFT,
                TalkShortcut {
                    virtual_key: RIGHT_CONTROL_VIRTUAL_KEY,
                    shift: true,
                    ..Default::default()
                },
            ),
        ] {
            let mut input = egui::InputState::default();
            input.focused = true;
            input.events.push(key_press(key, None, modifiers, false));
            let updated = interface_scale(&mut input, Some(talk), scale);
            assert_eq!(serde_json::to_string(&updated).unwrap(), "125");
            assert_eq!(input.events.len(), 1);
        }
    }

    #[test]
    fn zoom_requires_focus_and_supports_main_keyboard_and_numpad() {
        let mut input = egui::InputState::default();
        input.focused = false;
        let initial = InterfaceScale::default();
        input
            .events
            .push(key_press(Key::Num0, None, Modifiers::CTRL, false));
        let zoomed = initial.increased();
        assert_eq!(interface_scale(&mut input, None, zoomed), zoomed);
        input.focused = true;
        assert_eq!(interface_scale(&mut input, None, zoomed), initial);
        for (key, modifiers) in [
            (Key::Equals, Modifiers::CTRL),
            (Key::Equals, Modifiers::CTRL | Modifiers::SHIFT),
            (Key::Plus, Modifiers::CTRL),
        ] {
            input.events.push(key_press(key, None, modifiers, false));
            assert_eq!(interface_scale(&mut input, None, initial), zoomed);
            assert!(input.events.is_empty());
        }
    }
}
