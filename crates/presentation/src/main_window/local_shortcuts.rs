use super::Message;
use campfire_application::profile::preferences::{ShortcutAction, ShortcutBinding, TalkShortcut};
use iced::{
    Event,
    keyboard::{
        self, Key,
        key::{Code, Named, Physical},
    },
    window,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Action {
    Settings,
    Find { all_rooms: bool },
    Panels { reverse: bool },
    Call(ShortcutAction),
}

pub(super) fn listen(event: Event, id: window::Id) -> Option<Message> {
    let Event::Keyboard(keyboard::Event::KeyPressed {
        key,
        physical_key,
        modifiers,
        repeat: false,
        ..
    }) = event
    else {
        return None;
    };
    if modifiers.alt() || modifiers.logo() {
        return None;
    }
    let control = modifiers.control();
    let shift = modifiers.shift();
    let (action, virtual_key) = match (&key, control, shift) {
        (Key::Named(Named::F6), false, _) => (Action::Panels { reverse: shift }, 0x75),
        (Key::Named(Named::F11), false, false) => (Action::Call(ShortcutAction::Fullscreen), 0x7a),
        _ if control
            && !shift
            && (physical_key == Physical::Code(Code::Comma)
                || matches!(&key, Key::Character(character) if character.as_str() == ",")) =>
        {
            (Action::Settings, 0xbc)
        }
        _ if control => match key
            .to_latin(physical_key)
            .map(|key| key.to_ascii_uppercase())
        {
            Some('F') => (Action::Find { all_rooms: shift }, u16::from(b'F')),
            Some('M') if shift => (Action::Call(ShortcutAction::Mute), u16::from(b'M')),
            Some('D') if shift => (Action::Call(ShortcutAction::Deafen), u16::from(b'D')),
            _ => return None,
        },
        _ => return None,
    };
    Some(Message::LocalShortcut(
        id,
        action,
        ShortcutBinding {
            virtual_key,
            control,
            alt: false,
            shift,
        },
    ))
}

pub(super) fn reserved_for_talk(chord: ShortcutBinding, talk: Option<TalkShortcut>) -> bool {
    talk.is_some_and(|talk| {
        (talk.virtual_key == chord.virtual_key || talk.virtual_key == 0xa3 && chord.control)
            && (!talk.control || chord.control)
            && (!talk.alt || chord.alt)
            && (!talk.shift || chord.shift)
    })
}

pub(super) fn help(talk: Option<TalkShortcut>) -> iced::Element<'static, super::settings::Message> {
    use crate::localization::tr;
    use iced::{
        Length,
        widget::{column, row, rule, text},
    };
    let entries = [
        ("Ctrl+,", tr!(local_keys_settings), 0xbc, true, false),
        ("Ctrl+F", tr!(search_room_history), 0x46, true, false),
        ("Ctrl+Shift+F", tr!(search_all_rooms), 0x46, true, true),
        ("Ctrl+Enter", tr!(local_keys_submit), 0x0d, true, false),
        ("F6", tr!(local_keys_next_panel), 0x75, false, false),
        (
            "Shift+F6",
            tr!(local_keys_previous_panel),
            0x75,
            false,
            true,
        ),
        ("Ctrl+Shift+M", tr!(local_keys_microphone), 0x4d, true, true),
        ("Ctrl+Shift+D", tr!(local_keys_audio), 0x44, true, true),
        ("F11", tr!(local_keys_fullscreen), 0x7a, false, false),
        ("Ctrl++", tr!(local_keys_zoom_in), 0xbb, true, false),
        ("Ctrl+-", tr!(local_keys_zoom_out), 0xbd, true, false),
        ("Ctrl+0", tr!(local_keys_zoom_reset), 0x30, true, false),
    ];
    let mut body = column![
        rule::horizontal(1).style(super::appearance::rule_style),
        text(tr!(local_keys_title)).size(18),
        text(tr!(local_keys_hint)).size(12)
    ]
    .spacing(8);
    for (keys, label, virtual_key, control, shift) in entries {
        let binding = ShortcutBinding {
            virtual_key,
            control,
            shift,
            alt: false,
        };
        let reserved = reserved_for_talk(binding, talk);
        let mut entry = row![text(label).width(Length::Fill), text(keys).size(13)].spacing(12);
        if reserved {
            entry = entry.push(
                text(tr!(local_keys_ptt))
                    .size(11)
                    .color(super::appearance::WARNING),
            );
        }
        body = body.push(entry.wrap());
    }
    body.into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced::keyboard::{Location, Modifiers};

    #[test]
    fn search_chords_use_physical_keys_and_preserve_push_to_talk_priority() {
        let id = window::Id::unique();
        for (modifiers, all_rooms) in [
            (Modifiers::CTRL, false),
            (Modifiers::CTRL | Modifiers::SHIFT, true),
        ] {
            let press = Event::Keyboard(keyboard::Event::KeyPressed {
                key: Key::Character("а".into()),
                modified_key: Key::Character("а".into()),
                physical_key: Physical::Code(Code::KeyF),
                location: Location::Standard,
                modifiers,
                text: None,
                repeat: false,
            });
            let Some(Message::LocalShortcut(_, Action::Find { all_rooms: all }, chord)) =
                listen(press, id)
            else {
                panic!("expected history shortcut");
            };
            assert_eq!(all, all_rooms);
            assert!(reserved_for_talk(
                chord,
                Some(TalkShortcut {
                    virtual_key: u16::from(b'F'),
                    ..Default::default()
                })
            ));
        }
        assert!(reserved_for_talk(
            ShortcutBinding {
                virtual_key: 0x75,
                ..Default::default()
            },
            Some(TalkShortcut {
                virtual_key: 0x75,
                ..Default::default()
            }),
        ));
    }
}
