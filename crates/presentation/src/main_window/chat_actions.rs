//! Dialogs and composer state for actions on messages in the active room.

use campfire_application::{
    chat::room_actions::{
        ChatAction, ChatActionError, ChatActionResult, MessageTarget, PersonalPin,
    },
    room::RoomMessage,
};
use iced::{
    Element, Length, Subscription,
    keyboard::{Event, Key, key::Named},
    widget::{button, column, row, scrollable, text, text_editor},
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
    pub error: fn(&ChatActionError) -> String,
}

#[derive(Clone, Debug)]
pub(super) enum Message {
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
        target: MessageTarget,
        pinned: bool,
    },
    LoadPins,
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
    Pins(Vec<PersonalPin>),
}

#[derive(Default)]
pub(super) struct State {
    reply: Option<(MessageTarget, String)>,
    dialog: Option<Dialog>,
    pending: bool,
    error: Option<ChatActionError>,
}

impl State {
    pub(super) fn update(&mut self, message: Message) -> Option<ChatAction> {
        if self.pending {
            return None;
        }
        self.error = None;
        let action = match message {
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
            Message::Pin { target, pinned } => ChatAction::SetPersonalPin { target, pinned },
            Message::LoadPins => ChatAction::LoadPersonalPins,
            Message::Submit => match self.dialog.as_ref()? {
                Dialog::Edit { target, content } => ChatAction::Edit {
                    target: target.clone(),
                    text: content.text(),
                },
                Dialog::Delete(target) => ChatAction::Delete(target.clone()),
                Dialog::Pins(_) => return None,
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
            Ok(ChatActionResult::Pins(pins)) => self.dialog = Some(Dialog::Pins(pins)),
            Ok(ChatActionResult::PinChanged {
                target,
                pinned: false,
            }) => {
                if let Some(Dialog::Pins(pins)) = &mut self.dialog {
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
        self.dialog.is_some()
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
                .reply
                .as_ref()
                .is_some_and(|(target, _)| target.matches(message))
        {
            self.clear_reply();
        }
        if let Some(Dialog::Pins(pins)) = &mut self.dialog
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
                text(copy.reply).size(14),
                text(author).size(14).width(Length::Fill),
                button(copy.cancel).on_press_maybe(enabled.then_some(Message::ClearReply)),
            ]
            .spacing(8)
            .into(),
        )
    }

    pub(super) fn view(&self, copy: ChatActionsCopy) -> Option<Element<'_, Message>> {
        let can_act = !self.pending;
        let cancel = can_act.then_some(Message::Cancel);
        let submit = can_act.then_some(Message::Submit);
        let mut content = match self.dialog.as_ref()? {
            Dialog::Edit { content, .. } => {
                let mut editor = text_editor(content)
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
                    text(copy.edit).size(24),
                    editor,
                    row![
                        button(copy.cancel).on_press_maybe(cancel),
                        button(copy.save).on_press_maybe(submit)
                    ]
                    .spacing(8),
                ]
                .spacing(12)
            }
            Dialog::Delete(_) => column![
                text(copy.delete).size(24),
                text(copy.delete_notice),
                row![
                    button(copy.cancel).on_press_maybe(cancel),
                    button(copy.delete)
                        .style(button::danger)
                        .on_press_maybe(submit)
                ]
                .spacing(8),
            ]
            .spacing(12),
            Dialog::Pins(pins) => {
                let mut entries = column![].spacing(8);
                if pins.is_empty() {
                    entries = entries.push(text(copy.no_pins));
                }
                for pin in pins {
                    let preview = pin.message.as_ref().map_or_else(
                        || text((copy.error)(&ChatActionError::Unavailable)),
                        |message| text(&message.text),
                    );
                    let unpin = button(copy.unpin);
                    let unpin = if can_act {
                        unpin.on_press_with(move || Message::Pin {
                            target: pin.target.clone(),
                            pinned: false,
                        })
                    } else {
                        unpin
                    };
                    entries = entries.push(row![preview.width(Length::Fill), unpin].spacing(8));
                }
                column![
                    text(copy.pinned).size(24),
                    scrollable(entries).height(240),
                    button(copy.close).on_press_maybe(cancel),
                ]
                .spacing(12)
            }
        };
        if let Some(error) = &self.error {
            content = content.push(text((copy.error)(error)));
        }
        Some(content.width(Length::Fill).into())
    }
}

pub(super) fn message_controls(
    message: &RoomMessage,
    copy: ChatActionsCopy,
    enabled: bool,
) -> Element<'_, Message> {
    let mut actions = row![].spacing(4);
    if !message.deleted {
        let reply = button(copy.reply).style(button::text);
        let pin = button(copy.pin).style(button::text);
        actions = actions.push(if enabled {
            reply.on_press_with(move || Message::Reply {
                target: message.into(),
                author: message.author.clone(),
            })
        } else {
            reply
        });
        actions = actions.push(if enabled {
            pin.on_press_with(move || Message::Pin {
                target: message.into(),
                pinned: true,
            })
        } else {
            pin
        });
        if message.editable {
            let edit = button(copy.edit).style(button::text);
            actions = actions.push(if enabled {
                edit.on_press_with(move || Message::Edit {
                    target: message.into(),
                    text: message.text.clone(),
                })
            } else {
                edit
            });
        }
        if message.own {
            let delete = button(copy.delete).style(button::text);
            actions = actions.push(if enabled {
                delete.on_press_with(move || Message::Delete(message.into()))
            } else {
                delete
            });
        }
    }
    actions.into()
}

pub(super) fn pins_button(copy: ChatActionsCopy, enabled: bool) -> Element<'static, Message> {
    button(copy.pinned)
        .on_press_maybe(enabled.then_some(Message::LoadPins))
        .into()
}

pub(super) fn reply_quote<'a, ParentMessage: 'a>(
    original: Option<&'a RoomMessage>,
    copy: ChatActionsCopy,
) -> Element<'a, ParentMessage> {
    let mut quote = row![text(copy.reply).size(12)].spacing(6);
    if let Some(message) = original.filter(|message| !message.deleted) {
        let line = message.text.lines().next().unwrap_or_default();
        let preview_end = line
            .char_indices()
            .nth(100)
            .map_or(line.len(), |(index, _)| index);
        quote = quote
            .push(text(&message.author).size(12))
            .push(text(&line[..preview_end]).size(12));
    } else {
        quote = quote.push(text((copy.error)(&ChatActionError::Unavailable)).size(12));
    }
    quote.into()
}

pub(super) fn shortcuts() -> Subscription<Message> {
    iced::event::listen_with(|event, _, _| match event {
        iced::Event::Keyboard(Event::KeyPressed {
            key: Key::Named(Named::Escape),
            repeat: false,
            ..
        }) => Some(Message::Cancel),
        _ => None,
    })
}
