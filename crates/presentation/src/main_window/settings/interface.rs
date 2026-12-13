//! Appearance settings, with live preview and one pending profile write.

use super::super::{appearance, local_shortcuts};
use campfire_application::profile::preferences::{
    AccentChoice, Appearance, ChatDensity, InterfacePreferences, InterfaceScale, ShortcutBinding,
    TalkShortcut, ThemeChoice,
};
use iced::{
    Alignment, Color, Element, Length, Subscription, Theme, border, event,
    keyboard::{Event, Key},
    widget::{button, checkbox, column, container, row, rule, space, text},
};

/// Localized labels for the theme, scale and density settings.
#[derive(Clone, Copy)]
pub struct InterfaceCopy {
    pub title: &'static str,
    pub theme: &'static str,
    pub themes: [&'static str; ThemeChoice::ALL.len()],
    pub accent: &'static str,
    pub accents: [&'static str; 5],
    pub scale: &'static str,
    pub scale_hint: &'static str,
    pub density: &'static str,
    pub densities: [&'static str; 2],
    pub reduced_motion: &'static str,
    pub close_to_tray: &'static str,
    pub close_to_tray_hint: &'static str,
    pub density_hint: &'static str,
    pub save_failed: &'static str,
}

#[derive(Clone, Copy, Debug)]
pub(in crate::main_window) enum Message {
    Theme(ThemeChoice),
    Accent(AccentChoice),
    Scale(InterfaceScale),
    Density(ChatDensity),
    ReducedMotion(bool),
    CloseToTray(bool),
    ZoomIn,
    ZoomOut,
    ResetZoom,
}

impl Message {
    pub(super) fn is_zoom(self) -> bool {
        matches!(self, Self::ZoomIn | Self::ZoomOut | Self::ResetZoom)
    }
}

pub(super) struct Editor {
    saved: InterfacePreferences,
    pending: Option<InterfacePreferences>,
    theme: Theme,
    save_failed: bool,
}

impl Editor {
    pub(super) fn new(mut saved: InterfacePreferences) -> Self {
        saved.scale.normalize();
        Self {
            saved,
            pending: None,
            theme: appearance::theme(saved.appearance),
            save_failed: false,
        }
    }

    pub(super) fn is_saving(&self) -> bool {
        self.pending.is_some()
    }

    pub(super) fn preferences(&self) -> InterfacePreferences {
        self.pending.unwrap_or(self.saved)
    }

    pub(super) fn theme(&self) -> &Theme {
        &self.theme
    }

    pub(super) fn update(&mut self, message: Message) -> Option<InterfacePreferences> {
        if self.is_saving() {
            return None;
        }
        let mut preferences = self.saved;
        match message {
            Message::Theme(theme) => preferences.appearance.theme = theme,
            Message::Accent(accent) => preferences.appearance.accent = accent,
            Message::Scale(scale) => preferences.scale = scale,
            Message::Density(density) => preferences.chat_density = density,
            Message::ReducedMotion(value) => preferences.reduced_motion = value,
            Message::CloseToTray(enabled) => preferences.close_to_tray = enabled,
            Message::ZoomIn => preferences.scale = preferences.scale.increased(),
            Message::ZoomOut => preferences.scale = preferences.scale.decreased(),
            Message::ResetZoom => preferences.scale = InterfaceScale::default(),
        }
        if preferences == self.saved {
            return None;
        }
        if preferences.appearance != self.saved.appearance {
            self.theme = appearance::theme(preferences.appearance);
        }
        self.pending = Some(preferences);
        self.save_failed = false;
        Some(preferences)
    }

    pub(super) fn complete_save(&mut self, success: bool) {
        let Some(pending) = self.pending.take() else {
            return;
        };
        if success {
            self.saved = pending;
        } else if pending.appearance != self.saved.appearance {
            self.theme = appearance::theme(self.saved.appearance);
        }
        self.save_failed = !success;
    }

    pub(super) fn view(&self, copy: InterfaceCopy, tray_available: bool) -> Element<'_, Message> {
        let preferences = self.preferences();
        let editable = !self.is_saving();
        let themes = options(
            ThemeChoice::ALL
                .into_iter()
                .zip(copy.themes)
                .map(|(theme, label)| {
                    let color = appearance::workspace_color(Appearance {
                        theme,
                        ..preferences.appearance
                    });
                    (theme, swatch(color, label))
                }),
            preferences.appearance.theme,
            editable,
            Message::Theme,
        );
        let accents = options(
            AccentChoice::ALL
                .into_iter()
                .zip(copy.accents)
                .map(|(accent, label)| (accent, swatch(appearance::accent_color(accent), label))),
            preferences.appearance.accent,
            editable,
            Message::Accent,
        );
        let scales = options(
            InterfaceScale::PRESETS
                .map(|scale| (scale, text(format!("{}%", scale.percent())).size(14).into())),
            preferences.scale,
            editable,
            Message::Scale,
        );
        let density = options(
            [ChatDensity::Comfortable, ChatDensity::Compact]
                .into_iter()
                .zip(copy.densities)
                .map(|(density, label)| (density, text(label).size(14).into())),
            preferences.chat_density,
            editable,
            Message::Density,
        );
        let mut form = column![
            text(copy.title).size(21),
            column![
                text(copy.theme).size(14),
                themes,
                text(copy.accent).size(14),
                accents
            ]
            .spacing(9),
            rule::horizontal(1).style(appearance::rule_style),
            column![
                text(copy.scale).size(14),
                scales,
                hint(copy.scale_hint),
                text(copy.density).size(14),
                density,
                hint(copy.density_hint),
                checkbox(preferences.reduced_motion)
                    .label(copy.reduced_motion)
                    .style(appearance::fields::checkbox)
                    .on_toggle_maybe(editable.then_some(Message::ReducedMotion)),
            ]
            .spacing(9),
            rule::horizontal(1).style(appearance::rule_style),
            column![
                checkbox(preferences.close_to_tray)
                    .label(copy.close_to_tray)
                    .style(appearance::fields::checkbox)
                    .on_toggle_maybe((editable && tray_available).then_some(Message::CloseToTray)),
                hint(copy.close_to_tray_hint),
            ]
            .spacing(6),
        ]
        .spacing(16)
        .width(Length::Fill);
        if self.save_failed {
            form = form.push(text(copy.save_failed).color(appearance::DANGER));
        }
        form.into()
    }
}

pub(super) fn zoom_shortcuts(talk: Option<TalkShortcut>) -> Subscription<Message> {
    event::listen_with(|event, status, _| {
        if status != event::Status::Ignored {
            return None;
        }
        match event {
            iced::Event::Keyboard(event) => Some(event),
            _ => None,
        }
    })
    .with(talk)
    .filter_map(|(talk, event)| zoom_shortcut(event, talk))
}

fn zoom_shortcut(event: Event, talk: Option<TalkShortcut>) -> Option<Message> {
    let Event::KeyPressed {
        key,
        modifiers,
        repeat: false,
        ..
    } = event
    else {
        return None;
    };
    if !modifiers.control() || modifiers.alt() || modifiers.logo() {
        return None;
    }
    let (message, virtual_key) = match key.as_ref() {
        Key::Character("=" | "+") => (Message::ZoomIn, 0xbb),
        Key::Character("-") if !modifiers.shift() => (Message::ZoomOut, 0xbd),
        Key::Character("0") if !modifiers.shift() => (Message::ResetZoom, u16::from(b'0')),
        _ => return None,
    };
    let chord = ShortcutBinding {
        virtual_key,
        control: true,
        alt: false,
        shift: modifiers.shift(),
    };
    (!local_shortcuts::reserved_for_talk(chord, talk)).then_some(message)
}

fn hint(label: &str) -> iced::widget::Text<'_> {
    text(label).size(13).color(appearance::MUTED)
}

fn swatch(color: Color, label: &'static str) -> Element<'static, Message> {
    row![
        container(space().width(13).height(13)).style(move |_| {
            container::Style::default().background(color).border(
                border::rounded(4)
                    .width(1)
                    .color(Color::from_rgba(1.0, 1.0, 1.0, 0.26)),
            )
        }),
        text(label).size(14),
    ]
    .spacing(7)
    .align_y(Alignment::Center)
    .into()
}

fn options<T: Copy + PartialEq>(
    options: impl IntoIterator<Item = (T, Element<'static, Message>)>,
    current: T,
    editable: bool,
    on_change: fn(T) -> Message,
) -> Element<'static, Message> {
    row(options.into_iter().map(|(value, label)| {
        let is_selected = value == current;
        button(label)
            .padding([7, 10])
            .style(if is_selected {
                appearance::selected_tab
            } else {
                appearance::quiet
            })
            .on_press_maybe((editable && !is_selected).then(|| on_change(value)))
            .into()
    }))
    .spacing(6)
    .wrap()
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced::keyboard::{
        Location, Modifiers,
        key::{Code, Physical},
    };

    fn key_press(character: &str, modifiers: Modifiers, repeat: bool) -> Event {
        Event::KeyPressed {
            key: Key::Character(character.into()),
            modified_key: Key::Character(character.into()),
            physical_key: Physical::Code(match character {
                "0" => Code::Digit0,
                "-" => Code::Minus,
                _ => Code::Equal,
            }),
            location: Location::Standard,
            modifiers,
            text: None,
            repeat,
        }
    }

    #[test]
    fn zoom_preserves_scale_when_push_to_talk_reserves_the_chord() {
        let initial = InterfacePreferences {
            scale: InterfaceScale::default().increased(),
            ..Default::default()
        };
        for (character, modifiers, talk) in [
            (
                "0",
                Modifiers::CTRL,
                TalkShortcut {
                    virtual_key: u16::from(b'0'),
                    ..Default::default()
                },
            ),
            (
                "0",
                Modifiers::CTRL,
                TalkShortcut {
                    virtual_key: u16::from(b'0'),
                    control: true,
                    ..Default::default()
                },
            ),
            (
                "-",
                Modifiers::CTRL,
                TalkShortcut {
                    virtual_key: 0xa3,
                    ..Default::default()
                },
            ),
            (
                "+",
                Modifiers::CTRL | Modifiers::SHIFT,
                TalkShortcut {
                    virtual_key: 0xa3,
                    shift: true,
                    ..Default::default()
                },
            ),
        ] {
            let mut editor = Editor::new(initial);
            if let Some(message) = zoom_shortcut(key_press(character, modifiers, false), Some(talk))
            {
                editor.update(message);
            }
            assert_eq!(editor.preferences(), initial);
            assert!(!editor.is_saving());
        }
    }

    #[test]
    fn zoom_still_works_with_push_to_talk_disabled_or_a_different_chord() {
        for talk in [
            None,
            Some(TalkShortcut::default()),
            Some(TalkShortcut {
                virtual_key: u16::from(b'0'),
                shift: true,
                ..Default::default()
            }),
            Some(TalkShortcut {
                virtual_key: u16::from(b'0'),
                alt: true,
                ..Default::default()
            }),
        ] {
            assert!(matches!(
                zoom_shortcut(key_press("0", Modifiers::CTRL, false), talk),
                Some(Message::ResetZoom)
            ));
        }
        for character in ["=", "+"] {
            for modifiers in [Modifiers::CTRL, Modifiers::CTRL | Modifiers::SHIFT] {
                assert!(matches!(
                    zoom_shortcut(key_press(character, modifiers, false), None),
                    Some(Message::ZoomIn)
                ));
            }
        }
        assert!(matches!(
            zoom_shortcut(key_press("-", Modifiers::CTRL, false), None),
            Some(Message::ZoomOut)
        ));
    }

    #[test]
    fn zoom_ignores_repeat_and_unrelated_modifiers() {
        for character in ["0", "-", "+", "="] {
            assert!(zoom_shortcut(key_press(character, Modifiers::CTRL, true), None).is_none());
            for modifiers in [
                Modifiers::empty(),
                Modifiers::CTRL | Modifiers::ALT,
                Modifiers::CTRL | Modifiers::LOGO,
            ] {
                assert!(zoom_shortcut(key_press(character, modifiers, false), None).is_none());
            }
        }
        for character in ["0", "-"] {
            assert!(
                zoom_shortcut(
                    key_press(character, Modifiers::CTRL | Modifiers::SHIFT, false),
                    None
                )
                .is_none()
            );
        }
    }

    #[test]
    fn a_failed_save_restores_the_previous_palette_and_scale() {
        let initial = InterfacePreferences::default();
        let mut editor = Editor::new(initial);
        let classic = editor.theme().palette();

        let pending = editor.update(Message::Theme(ThemeChoice::Black)).unwrap();
        assert_eq!(editor.preferences(), pending);
        assert_ne!(editor.theme().palette(), classic);
        editor.complete_save(false);
        assert_eq!(editor.preferences(), initial);
        assert_eq!(editor.theme().palette(), classic);

        let pending = editor.update(Message::ZoomIn).unwrap();
        assert_eq!(pending.scale.percent(), 110);
        assert_eq!(editor.preferences(), pending);
        assert!(editor.update(Message::ZoomOut).is_none());
        editor.complete_save(false);
        assert_eq!(editor.preferences(), initial);
    }
}
