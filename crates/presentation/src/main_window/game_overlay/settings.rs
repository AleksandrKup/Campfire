use super::{Action, OverlayCopy, Panel};
use crate::localization::tr;
use crate::main_window::{
    appearance::{self, fields},
    settings::Message,
};
use campfire_application::profile::preferences::{ShortcutAction, ShortcutBinding, ShortcutEntry};
use iced::{
    Alignment, Element, Length,
    widget::{button, checkbox, column, pick_list, row, rule, slider, text},
};

impl Panel {
    pub(in crate::main_window) fn settings(&self, copy: OverlayCopy) -> Element<'_, Message> {
        let preferences = &self.preferences;
        let mut body = column![
            text(copy.overlay).size(18),
            checkbox(preferences.enabled)
                .style(fields::checkbox)
                .label(copy.enabled)
                .on_toggle(|enabled| Message::Overlay(Action::Enabled(enabled))),
            numeric(
                copy.opacity,
                preferences.opacity_percent,
                30..=100,
                Action::Opacity
            ),
            numeric(
                copy.font_size,
                preferences.font_size.round() as u8,
                10..=24,
                Action::FontSize
            ),
            numeric(copy.rows, preferences.visible_members, 1..=20, Action::Rows),
            text(copy.reset_hint).size(13),
            row![
                button(if self.preview {
                    copy.done
                } else {
                    copy.preview
                })
                .style(appearance::accent)
                .on_press(Message::Overlay(if self.preview {
                    Action::Done
                } else {
                    Action::Preview
                })),
                button(copy.reset_position)
                    .style(appearance::quiet)
                    .on_press(Message::Overlay(Action::ResetPosition)),
            ]
            .spacing(8)
            .wrap(),
            rule::horizontal(1).style(appearance::rule_style),
            text(copy.shortcuts).size(18),
            text(copy.shortcut_hint).size(13),
        ]
        .spacing(9);
        let keys: Vec<_> = (0x70..=0x87)
            .filter(|key| *key != 0x7b)
            .chain(0x41..=0x5a)
            .chain(0x30..=0x39)
            .map(KeyChoice)
            .collect();
        for action in ShortcutAction::ALL {
            body = body.push(shortcut_editor(
                action,
                self.shortcuts.entry(action),
                copy.shortcut_labels[action as usize],
                keys.clone(),
            ));
        }
        if !self.shortcut_status.errors.is_empty() {
            body = body.push(
                button(copy.retry)
                    .style(appearance::quiet)
                    .on_press(Message::Overlay(Action::RetryShortcut)),
            );
        }
        for error in &self.shortcut_status.errors {
            body = body.push(text((copy.shortcut_issue)(&copy, error)).color(appearance::DANGER));
        }
        if self.save_failed {
            body = body.push(
                row![
                    text(copy.save_error),
                    button(copy.retry)
                        .style(appearance::quiet)
                        .on_press(Message::Overlay(Action::RetrySave))
                ]
                .spacing(8),
            );
        }
        if self.window_failed {
            body = body.push(text(copy.window_error).color(appearance::DANGER));
        }
        body.into()
    }
}

fn shortcut_editor(
    action: ShortcutAction,
    shortcut: ShortcutEntry,
    label: &'static str,
    keys: Vec<KeyChoice>,
) -> Element<'static, Message> {
    let binding = shortcut.binding;
    let change_binding = move |binding| {
        Message::Overlay(Action::Shortcut(
            action,
            ShortcutEntry {
                binding,
                ..shortcut
            },
        ))
    };
    column![
        checkbox(shortcut.enabled)
            .style(fields::checkbox)
            .label(label)
            .width(Length::Fill)
            .on_toggle(move |enabled| {
                Message::Overlay(Action::Shortcut(
                    action,
                    ShortcutEntry {
                        enabled,
                        ..shortcut
                    },
                ))
            }),
        row![
            checkbox(binding.control)
                .style(fields::checkbox)
                .label(tr!(shortcut_key_ctrl))
                .on_toggle(move |control| change_binding(ShortcutBinding { control, ..binding })),
            checkbox(binding.alt)
                .style(fields::checkbox)
                .label(tr!(shortcut_key_alt))
                .on_toggle(move |alt| change_binding(ShortcutBinding { alt, ..binding })),
            checkbox(binding.shift)
                .style(fields::checkbox)
                .label(tr!(shortcut_key_shift))
                .on_toggle(move |shift| change_binding(ShortcutBinding { shift, ..binding })),
            pick_list(keys, Some(KeyChoice(binding.virtual_key)), move |key| {
                change_binding(ShortcutBinding {
                    virtual_key: key.0,
                    ..binding
                })
            })
            .style(fields::pick_list)
            .menu_style(fields::pick_menu),
        ]
        .align_y(Alignment::Center)
        .spacing(10)
        .wrap(),
    ]
    .spacing(6)
    .into()
}

fn numeric(
    label: &str,
    value: u8,
    range: std::ops::RangeInclusive<u8>,
    action: fn(u8) -> Action,
) -> Element<'_, Message> {
    column![
        row![
            text(label).width(Length::Fill),
            text(value.to_string()).width(32).align_x(Alignment::End)
        ]
        .spacing(8),
        slider(range, value, move |value| Message::Overlay(action(value))).style(fields::slider),
    ]
    .spacing(5)
    .into()
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct KeyChoice(u16);

impl std::fmt::Display for KeyChoice {
    fn fmt(&self, output: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if (0x70..=0x87).contains(&self.0) {
            write!(output, "F{}", self.0 - 0x6f)
        } else {
            write!(
                output,
                "{}",
                char::from_u32(u32::from(self.0)).unwrap_or('?')
            )
        }
    }
}
