//! Dialogs and composer state for actions on messages in the active room.

use super::appearance::{self, Icon};
use super::chat::{MediaCaption, display_text};
use campfire_application::{
    chat::room_actions::{
        ChatAction, ChatActionError, ChatActionResult, MessageTarget, PinPreview, PinScope,
    },
    room::{RoomMessage, RoomWorkspace},
    session::QueueUnavailable,
};
use iced::{
    Element, Length,
    keyboard::{Key, key::Named},
    widget::{button, column, container, row, rule, scrollable, space, text, text_editor},
};
use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
};

#[derive(Clone, Copy)]
pub struct ChatActionsCopy {
    pub reply: &'static str,
    pub edit: &'static str,
    pub delete: &'static str,
    pub delete_notice: &'static str,
    pub pin: &'static str,
    pub unpin: &'static str,
    pub pinned: &'static str,
    pub save: &'static str,
    pub cancel: &'static str,
    pub close: &'static str,
    pub no_pins: &'static str,
    pub shared: &'static str,
    pub mine: &'static str,
    pub pin_for_room: &'static str,
    pub unpin_for_room: &'static str,
    pub no_shared_pins: &'static str,
    pub shared_hint: &'static str,
    pub media_caption: MediaCaption,
    pub error: fn(&ChatActionError) -> String,
}

#[derive(Clone, Debug)]
pub(super) enum Message {
    ToggleMenu(MessageTarget),
    Reply {
        target: MessageTarget,
        author: String,
    },
    Edit {
        target: MessageTarget,
        text: String,
    },
    Delete(MessageTarget),
    EditText(text_editor::Action),
    Pin {
        scope: PinScope,
        target: MessageTarget,
        pinned: bool,
    },
    LoadPins(PinScope),
    Jump(MessageTarget, campfire_application::room::TextChannel),
    Submit,
    Cancel,
    ClearReply,
}

enum Dialog {
    Edit {
        target: MessageTarget,
        content: text_editor::Content,
    },
    Delete(MessageTarget),
    Pins(PinScope, Vec<PinPreview>),
}

#[derive(Default)]
pub(super) struct State {
    reply: Option<(MessageTarget, String)>,
    menu: Option<MessageTarget>,
    dialog: Option<Dialog>,
    pending: bool,
    error: Option<ChatActionError>,
    can_manage_shared_pins: bool,
    shared_pins: HashMap<String, HashSet<String>>,
    refresh_shared: bool,
}

impl State {
    pub(super) fn new(can_manage_shared_pins: bool) -> Self {
        Self {
            can_manage_shared_pins,
            ..Self::default()
        }
    }

    pub(super) fn shared_pins_changed(&mut self, pins: Vec<MessageTarget>) {
        let mut by_author = HashMap::<String, HashSet<String>>::new();
        for target in pins {
            by_author
                .entry(target.author_id)
                .or_default()
                .insert(target.message_id);
        }
        if self.shared_pins == by_author {
            return;
        }
        self.shared_pins = by_author;
        if let Some(Dialog::Pins(PinScope::Shared, current)) = &mut self.dialog {
            current.retain(|pin| {
                self.shared_pins
                    .get(&pin.target.author_id)
                    .is_some_and(|messages| messages.contains(&pin.target.message_id))
            });
            self.refresh_shared = true;
        }
    }

    pub(super) fn refresh_shared_pins(&mut self, workspace: &mut impl RoomWorkspace) {
        if !self.refresh_shared || self.pending {
            return;
        }
        if !matches!(self.dialog, Some(Dialog::Pins(PinScope::Shared, _))) {
            self.refresh_shared = false;
            return;
        }
        match workspace.chat_action(ChatAction::LoadPins(PinScope::Shared)) {
            Ok(()) => {
                self.pending = true;
                self.refresh_shared = false;
            }
            Err(ChatActionError::Queue(QueueUnavailable::Full)) => {}
            Err(error) => {
                self.error = Some(error);
                self.refresh_shared = false;
            }
        }
    }

    pub(super) fn needs_pin_refresh(&self) -> bool {
        self.refresh_shared && !self.pending
    }

    pub(super) fn update(&mut self, message: Message) -> Option<ChatAction> {
        if self.pending {
            return None;
        }
        self.error = None;
        let previous_menu = self.menu.take();
        let action = match message {
            Message::ToggleMenu(target) => {
                self.menu = (previous_menu.as_ref() != Some(&target)).then_some(target);
                return None;
            }
            Message::Reply { target, author } => {
                self.reply = Some((target, author));
                return None;
            }
            Message::ClearReply => {
                self.clear_reply();
                return None;
            }
            Message::Edit { target, text } => {
                self.dialog = Some(Dialog::Edit {
                    target,
                    content: text_editor::Content::with_text(&text),
                });
                return None;
            }
            Message::Delete(target) => {
                self.dialog = Some(Dialog::Delete(target));
                return None;
            }
            Message::EditText(action) => {
                if let Some(Dialog::Edit { content, .. }) = &mut self.dialog {
                    content.perform(action);
                }
                return None;
            }
            Message::Cancel => {
                self.dialog = None;
                return None;
            }
            Message::Jump(..) => return None,
            Message::Pin {
                scope,
                target,
                pinned,
            } => ChatAction::SetPin {
                scope,
                target,
                pinned,
            },
            Message::LoadPins(scope) => ChatAction::LoadPins(scope),
            Message::Submit => match self.dialog.as_ref()? {
                Dialog::Edit { target, content } => ChatAction::Edit {
                    target: target.clone(),
                    text: content.text(),
                },
                Dialog::Delete(target) => ChatAction::Delete(target.clone()),
                Dialog::Pins(_, _) => return None,
            },
        };
        self.pending = true;
        Some(action)
    }

    pub(super) fn complete(&mut self, result: Result<ChatActionResult, ChatActionError>) {
        if !self.pending {
            return;
        }
        self.pending = false;
        match result {
            Ok(ChatActionResult::Changed) => self.dialog = None,
            Ok(ChatActionResult::Pins { scope, pins }) => {
                self.dialog = Some(Dialog::Pins(scope, pins))
            }
            Ok(ChatActionResult::PinChanged {
                scope,
                target,
                pinned: false,
            }) => {
                if let Some(Dialog::Pins(active_scope, pins)) = &mut self.dialog
                    && *active_scope == scope
                {
                    pins.retain(|pin| pin.target != target);
                }
            }
            Ok(ChatActionResult::PinChanged { .. }) => {}
            Err(error) => self.error = Some(error),
        }
    }

    pub(super) fn is_busy(&self) -> bool {
        self.pending
    }

    pub(super) fn dialog_open(&self) -> bool {
        self.dialog.is_some() || self.menu.is_some()
    }

    pub(super) fn menu_target(&self) -> Option<&MessageTarget> {
        self.menu.as_ref()
    }

    pub(super) fn error(&self) -> Option<&ChatActionError> {
        self.error.as_ref()
    }

    pub(super) fn reply_target(&self) -> Option<MessageTarget> {
        self.reply.as_ref().map(|(target, _)| target.clone())
    }

    pub(super) fn clear_reply(&mut self) {
        self.reply = None;
    }

    pub(super) fn message_changed(&mut self, message: &RoomMessage) {
        if message.deleted
            && self
                .menu
                .as_ref()
                .is_some_and(|target| target.matches(message))
        {
            self.menu = None;
        }
        if message.deleted
            && self
                .reply
                .as_ref()
                .is_some_and(|(target, _)| target.matches(message))
        {
            self.clear_reply();
        }
        if let Some(Dialog::Pins(_, pins)) = &mut self.dialog
            && let Some(pin) = pins.iter_mut().find(|pin| pin.target.matches(message))
        {
            pin.message = (!message.deleted).then(|| message.clone());
        }
    }

    pub(super) fn reply_banner(
        &self,
        copy: ChatActionsCopy,
        enabled: bool,
    ) -> Option<Element<'_, Message>> {
        let (_, author) = self.reply.as_ref()?;
        Some(
            row![
                text(copy.reply).size(14).color(appearance::MUTED),
                text(author).size(14).width(Length::Fill),
                appearance::icon_button(
                    Icon::Close,
                    appearance::MUTED,
                    copy.cancel,
                    enabled.then_some(Message::ClearReply),
                ),
            ]
            .spacing(8)
            .into(),
        )
    }

    pub(super) fn view(&self, copy: ChatActionsCopy) -> Option<Element<'_, Message>> {
        let can_act = !self.pending;
        let cancel = can_act.then_some(Message::Cancel);
        let submit = can_act.then_some(Message::Submit);
        let dialog = self.dialog.as_ref()?;
        let max_width = match dialog {
            Dialog::Edit { .. } => 560,
            Dialog::Delete(_) => 520,
            Dialog::Pins(..) => 660,
        };
        let title = match dialog {
            Dialog::Edit { .. } => copy.edit,
            Dialog::Delete(_) => copy.delete,
            Dialog::Pins(..) => copy.pinned,
        };
        let header = row![
            text(title).size(21).width(Length::Fill),
            appearance::icon_button(Icon::Close, appearance::MUTED, copy.close, cancel.clone()),
        ]
        .spacing(8)
        .align_y(iced::Alignment::Center);
        let mut content = match dialog {
            Dialog::Edit { content, .. } => {
                let mut editor = text_editor(content)
                    .style(appearance::fields::text_editor)
                    .height(160)
                    .padding(8)
                    .key_binding(|press| {
                        if press.key == Key::Named(Named::Enter) && press.modifiers.command() {
                            return Some(text_editor::Binding::Custom(Message::Submit));
                        }
                        text_editor::Binding::from_key_press(press)
                    });
                if can_act {
                    editor = editor.on_action(Message::EditText);
                }
                column![
                    editor,
                    row![
                        space::horizontal(),
                        button(copy.cancel)
                            .style(appearance::quiet)
                            .on_press_maybe(cancel),
                        button(copy.save)
                            .style(appearance::accent)
                            .on_press_maybe(submit)
                    ]
                    .spacing(8),
                ]
                .spacing(12)
            }
            Dialog::Delete(_) => column![
                text(copy.delete_notice),
                row![
                    space::horizontal(),
                    button(copy.cancel)
                        .style(appearance::quiet)
                        .on_press_maybe(cancel),
                    button(copy.delete)
                        .style(appearance::danger)
                        .on_press_maybe(submit)
                ]
                .spacing(8),
            ]
            .spacing(12),
            Dialog::Pins(scope, pins) => {
                let shared = *scope == PinScope::Shared;
                let mut entries = column![].spacing(8);
                if pins.is_empty() {
                    entries = entries.push(text(if shared {
                        copy.no_shared_pins
                    } else {
                        copy.no_pins
                    }));
                }
                for pin in pins {
                    let preview = if let Some(message) = &pin.message {
                        let mut details = column![
                            text(&message.author)
                                .size(14)
                                .wrapping(text::Wrapping::WordOrGlyph)
                        ]
                        .spacing(4);
                        if !message.text.is_empty() || message.media.is_some() {
                            details = details.push(
                                text(display_text(
                                    &message.text,
                                    message.media.as_ref(),
                                    copy.media_caption,
                                ))
                                .wrapping(text::Wrapping::WordOrGlyph),
                            );
                        }
                        for file in &message.attachments {
                            details = details
                                .push(text(&file.name).wrapping(text::Wrapping::WordOrGlyph));
                        }
                        details
                    } else {
                        column![text((copy.error)(&ChatActionError::Unavailable))]
                    };
                    let mut actions = row![].spacing(6).width(Length::Fill);
                    if let Some(message) = &pin.message {
                        actions =
                            actions.push(
                                button(crate::localization::tr!(timeline_jump))
                                    .style(appearance::quiet)
                                    .on_press_maybe(can_act.then(|| {
                                        Message::Jump(pin.target.clone(), message.channel)
                                    })),
                            );
                    }
                    if !shared || self.can_manage_shared_pins {
                        let unpin = button(if shared {
                            copy.unpin_for_room
                        } else {
                            copy.unpin
                        })
                        .style(appearance::quiet);
                        actions = actions.push(if can_act {
                            unpin.on_press_with(move || Message::Pin {
                                scope: *scope,
                                target: pin.target.clone(),
                                pinned: false,
                            })
                        } else {
                            unpin
                        });
                    }
                    let mut entry = column![preview.width(Length::Fill)].spacing(8);
                    if pin.message.is_some() || !shared || self.can_manage_shared_pins {
                        entry = entry.push(actions.wrap().align_x(iced::Alignment::End));
                    }
                    entries = entries.push(
                        container(entry)
                            .padding(10)
                            .width(Length::Fill)
                            .style(|theme| appearance::card(theme, 8.0)),
                    );
                }
                let mut content = column![
                    row![
                        button(copy.shared)
                            .style(if shared {
                                appearance::selected_tab
                            } else {
                                appearance::muted
                            })
                            .on_press_maybe(
                                (can_act && !shared).then_some(Message::LoadPins(PinScope::Shared))
                            ),
                        button(copy.mine)
                            .style(if shared {
                                appearance::muted
                            } else {
                                appearance::selected_tab
                            })
                            .on_press_maybe(
                                (can_act && shared)
                                    .then_some(Message::LoadPins(PinScope::Personal))
                            ),
                    ]
                    .spacing(8)
                    .wrap(),
                ]
                .spacing(12);
                if shared {
                    content =
                        content.push(text(copy.shared_hint).size(13).color(appearance::MUTED));
                }
                content.push(
                    scrollable(entries)
                        .style(appearance::fields::scrollable)
                        .height(240),
                )
            }
        };
        if let Some(error) = &self.error {
            content = content.push(text((copy.error)(error)));
        }
        Some(
            container(column![header, content].spacing(16))
                .padding(20)
                .width(Length::Fill)
                .max_width(max_width)
                .style(appearance::dialog)
                .into(),
        )
    }
}

pub(super) fn inline_actions<'a>(
    message: &'a RoomMessage,
    state: &State,
    copy: ChatActionsCopy,
    enabled: bool,
) -> Element<'a, Message> {
    let enabled = enabled && !state.pending;
    let mut reply = button(text(copy.reply).size(14))
        .style(appearance::link)
        .padding([1, 5]);
    let mut more = button(appearance::icon(Icon::More, 16.0, appearance::MUTED))
        .style(
            if state
                .menu
                .as_ref()
                .is_some_and(|target| target.matches(message))
            {
                appearance::selected
            } else {
                appearance::link
            },
        )
        .padding([1, 4]);
    if enabled {
        reply = reply.on_press_with(move || Message::Reply {
            target: message.into(),
            author: message.author.clone(),
        });
        more = more.on_press_with(move || Message::ToggleMenu(message.into()));
    }
    row![reply, more].align_y(iced::Alignment::Center).into()
}

pub(super) fn menu_actions<'a>(
    message: &'a RoomMessage,
    state: &State,
    copy: ChatActionsCopy,
    enabled: bool,
) -> Option<Element<'a, Message>> {
    state
        .menu
        .as_ref()
        .filter(|target| target.matches(message))?;
    let enabled = enabled && !state.pending;
    let reply = action_button(copy.reply);
    let mut actions = column![if enabled {
        reply.on_press_with(move || Message::Reply {
            target: message.into(),
            author: message.author.clone(),
        })
    } else {
        reply
    }]
    .spacing(2);
    if message.editable {
        let edit = action_button(copy.edit);
        actions = actions.push(if enabled {
            edit.on_press_with(move || Message::Edit {
                target: message.into(),
                text: message.text.clone(),
            })
        } else {
            edit
        });
        actions = actions.push(rule::horizontal(1).style(appearance::rule_style));
    }
    let pin = action_button(copy.pin);
    actions = actions.push(if enabled {
        pin.on_press_with(move || Message::Pin {
            scope: PinScope::Personal,
            target: message.into(),
            pinned: true,
        })
    } else {
        pin
    });
    if state.can_manage_shared_pins {
        let pinned = state
            .shared_pins
            .get(&message.author_id)
            .is_some_and(|messages| messages.contains(&message.id));
        let shared = action_button(if pinned {
            copy.unpin_for_room
        } else {
            copy.pin_for_room
        });
        actions = actions.push(if enabled {
            shared.on_press_with(move || Message::Pin {
                scope: PinScope::Shared,
                target: message.into(),
                pinned: !pinned,
            })
        } else {
            shared
        });
    }
    if message.own {
        actions = actions.push(rule::horizontal(1).style(appearance::rule_style));
        let delete = action_button(copy.delete).style(appearance::danger);
        actions = actions.push(if enabled {
            delete.on_press_with(move || Message::Delete(message.into()))
        } else {
            delete
        });
    }
    Some(actions.width(Length::Fill).into())
}

fn action_button<'a>(label: &'static str) -> button::Button<'a, Message> {
    button(text(label).size(13))
        .style(appearance::link)
        .padding([7, 9])
        .width(Length::Fill)
}

pub(super) fn reply_quote<'a, ParentMessage: 'a>(
    original: Option<&'a RoomMessage>,
    copy: ChatActionsCopy,
) -> Element<'a, ParentMessage> {
    let mut quote = row![text(copy.reply).size(12)].spacing(6);
    if let Some(message) = original.filter(|message| !message.deleted) {
        let body = display_text(&message.text, message.media.as_ref(), copy.media_caption);
        let line = body.lines().next().unwrap_or_default();
        let preview_end = line
            .char_indices()
            .nth(100)
            .map_or(line.len(), |(index, _)| index);
        let preview = match body {
            Cow::Borrowed(text) => Cow::Borrowed(&text[..preview_end]),
            Cow::Owned(mut text) => {
                text.truncate(preview_end);
                Cow::Owned(text)
            }
        };
        quote = quote
            .push(text(&message.author).size(12))
            .push(text(preview).size(12));
    } else {
        quote = quote.push(text((copy.error)(&ChatActionError::Unavailable)).size(12));
    }
    quote.into()
}
