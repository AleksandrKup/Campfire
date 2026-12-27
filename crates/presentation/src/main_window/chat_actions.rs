//! Dialogs and composer state for actions on messages in the active room.

use super::appearance::{self, Icon};
use super::chat::{MediaCaption, display_text};
use super::local_shortcuts;
use campfire_application::{
    chat::room_actions::{
        ChatAction, ChatActionError, ChatActionResult, MessageTarget, PinPreview, PinScope,
    },
    profile::preferences::{ShortcutBinding, TalkShortcut},
    room::{RoomMessage, RoomWorkspace},
    session::QueueUnavailable,
};
use iced::{
    Element, Length, Point,
    keyboard::{Key, key::Named},
    widget::{button, column, container, row, rule, scrollable, space, text, text_editor},
};
use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant},
};

#[cfg(test)]
mod menu_tests;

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
    OpenMenu {
        target: MessageTarget,
        anchor: Point,
    },
    DismissMenu,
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
    menu_anchor: Option<Point>,
    dialog: Option<Dialog>,
    pending: bool,
    error: Option<ChatActionError>,
    can_manage_shared_pins: bool,
    shared_pins: HashMap<String, HashSet<String>>,
    refresh_shared: bool,
    personal_pins: HashSet<MessageTarget>,
    context_loaded: bool,
    resolved_revision: Option<u64>,
    loading_context: Option<u64>,
    context_retry: Option<Instant>,
    context_error: Option<ChatActionError>,
    references: HashMap<MessageTarget, Option<RoomMessage>>,
}

pub(super) const CONTEXT_RETRY_INTERVAL: Duration = Duration::from_secs(2);

impl State {
    pub(super) fn refresh_context<'a>(
        &mut self,
        revision: u64,
        messages: impl Iterator<Item = &'a RoomMessage> + Clone,
        workspace: &mut impl RoomWorkspace,
    ) {
        self.refresh_context_with(revision, messages, |action| workspace.chat_action(action));
    }

    fn refresh_context_with<'a>(
        &mut self,
        revision: u64,
        messages: impl Iterator<Item = &'a RoomMessage> + Clone,
        mut request: impl FnMut(ChatAction) -> Result<(), ChatActionError>,
    ) {
        if self.resolved_revision == Some(revision)
            || self.pending
            || self.loading_context.is_some()
            || self.dialog.is_some()
            || self
                .context_retry
                .is_some_and(|retry| Instant::now() < retry)
        {
            return;
        }
        let mut wanted: HashSet<_> = messages
            .clone()
            .filter_map(|message| message.reply_to.as_ref())
            .collect();
        if !wanted.is_empty() {
            let visible = super::chat::reply_sources(messages);
            wanted.retain(|target| {
                !visible.contains_key(&(target.author_id.as_str(), target.message_id.as_str()))
            });
        }
        self.references.retain(|target, _| wanted.contains(target));
        let mut missing: Vec<_> = wanted
            .into_iter()
            .filter(|target| !self.references.contains_key(target))
            .take(96)
            .cloned()
            .collect();
        missing.sort_by(|left, right| {
            (&left.author_id, &left.message_id).cmp(&(&right.author_id, &right.message_id))
        });
        if self.context_loaded && missing.is_empty() {
            self.resolved_revision = Some(revision);
            self.context_retry = None;
            self.context_error = None;
            return;
        }
        // A replaced room must never accept another room's late pin/reference result.
        static NEXT_CONTEXT_TICKET: AtomicU64 = AtomicU64::new(1);
        let ticket = NEXT_CONTEXT_TICKET.fetch_add(1, Ordering::Relaxed);
        match request(ChatAction::LoadContext {
            ticket,
            targets: missing,
        }) {
            Ok(()) => self.loading_context = Some(ticket),
            Err(error) => {
                self.context_retry = Some(Instant::now() + CONTEXT_RETRY_INTERVAL);
                self.context_error = Some(error);
            }
        }
    }

    pub(super) fn original(&self, target: &MessageTarget) -> Option<&RoomMessage> {
        self.references.get(target)?.as_ref()
    }

    pub(super) fn reference_known(&self, target: &MessageTarget) -> bool {
        self.references.contains_key(target)
    }

    pub(super) fn personally_pinned(&self, message: &RoomMessage) -> bool {
        !self.personal_pins.is_empty() && self.personal_pins.contains(&message.into())
    }

    pub(super) fn menu_anchor(&self) -> Option<Point> {
        self.menu_anchor
    }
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

    pub(super) fn needs_context_retry(&self) -> bool {
        self.context_retry.is_some()
            && self.loading_context.is_none()
            && !self.pending
            && self.dialog.is_none()
    }

    pub(super) fn update(&mut self, message: Message) -> Option<ChatAction> {
        if self.pending {
            return None;
        }
        self.error = None;
        self.menu = None;
        self.menu_anchor = None;
        let action = match message {
            Message::OpenMenu { target, anchor } => {
                self.menu = Some(target);
                self.menu_anchor = Some(anchor);
                return None;
            }
            Message::DismissMenu => {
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
        if let Ok(ChatActionResult::Context { ticket, result }) = result {
            if self.loading_context != Some(ticket) {
                return;
            }
            self.loading_context = None;
            match result {
                Ok(context) => {
                    self.context_retry = None;
                    self.context_error = None;
                    self.context_loaded = true;
                    self.personal_pins = context.personal_pins.into_iter().collect();
                    for reference in context.references {
                        self.references.insert(reference.target, reference.message);
                    }
                }
                Err(error) => {
                    self.context_retry = Some(Instant::now() + CONTEXT_RETRY_INTERVAL);
                    self.context_error = Some(error);
                }
            }
            return;
        }
        if !self.pending {
            return;
        }
        self.pending = false;
        match result {
            Ok(ChatActionResult::Context { .. }) => unreachable!("handled independently above"),
            Ok(ChatActionResult::Changed) => self.dialog = None,
            Ok(ChatActionResult::Pins { scope, pins }) => {
                self.dialog = Some(Dialog::Pins(scope, pins))
            }
            Ok(ChatActionResult::PinChanged {
                scope,
                target,
                pinned,
            }) => {
                if scope == PinScope::Personal {
                    if pinned {
                        self.personal_pins.insert(target.clone());
                    } else {
                        self.personal_pins.remove(&target);
                    }
                }
                if !pinned
                    && let Some(Dialog::Pins(active_scope, pins)) = &mut self.dialog
                    && *active_scope == scope
                {
                    pins.retain(|pin| pin.target != target);
                }
            }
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
        self.error.as_ref().or(self.context_error.as_ref())
    }

    pub(super) fn reply_target(&self) -> Option<MessageTarget> {
        self.reply.as_ref().map(|(target, _)| target.clone())
    }

    pub(super) fn clear_reply(&mut self) {
        self.reply = None;
    }

    pub(super) fn message_changed(&mut self, message: &RoomMessage) {
        if !self.references.is_empty()
            && let Some(original) = self.references.get_mut(&MessageTarget::from(message))
        {
            *original = (!message.deleted).then(|| message.clone());
        }
        if message.deleted
            && self
                .menu
                .as_ref()
                .is_some_and(|target| target.matches(message))
        {
            self.menu = None;
            self.menu_anchor = None;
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

    pub(super) fn view(
        &self,
        copy: ChatActionsCopy,
        talk: Option<TalkShortcut>,
    ) -> Option<Element<'_, Message>> {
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
                    .key_binding(move |press| {
                        if edit_submit_allowed(&press, talk) {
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
    if enabled {
        reply = reply.on_press_with(move || Message::Reply {
            target: message.into(),
            author: message.author.clone(),
        });
    }
    reply.into()
}

pub(super) fn context_menu<'a>(
    message: Option<&'a RoomMessage>,
    state: &State,
    reactions: &super::reactions::Controls,
    copy: ChatActionsCopy,
    reaction_copy: super::reactions::ReactionCopy,
    enabled: bool,
) -> Element<'a, super::Message> {
    let mut content = column![].spacing(6);
    if let Some(message) = message {
        content = content
            .push(
                reactions
                    .menu_buttons(message, reaction_copy, enabled)
                    .map(super::Message::Reactions),
            )
            .push(rule::horizontal(1).style(appearance::rule_style));
    }
    if let Some(actions) = message.and_then(|message| menu_actions(message, state, copy, enabled)) {
        content = content.push(actions.map(super::Message::ChatActions));
    } else {
        content = content.push(text((copy.error)(&ChatActionError::Unavailable)));
    }
    // At high DPI or in a small restored window, keep every action reachable.
    container(
        scrollable(content)
            .height(Length::Shrink)
            .style(appearance::fields::scrollable),
    )
    .padding(8)
    .width(264)
    .style(appearance::dialog)
    .into()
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
    }
    actions = actions.push(rule::horizontal(1).style(appearance::rule_style));
    let pinned = state.personally_pinned(message);
    let pin = action_button(if pinned { copy.unpin } else { copy.pin });
    actions = actions.push(if enabled && state.context_loaded {
        pin.on_press_with(move || Message::Pin {
            scope: PinScope::Personal,
            target: message.into(),
            pinned: !pinned,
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
        .padding([6, 8])
        .width(Length::Fill)
}

fn edit_submit_allowed(press: &text_editor::KeyPress, talk: Option<TalkShortcut>) -> bool {
    matches!(press.status, text_editor::Status::Focused { .. })
        && press.key == Key::Named(Named::Enter)
        && press.modifiers.command()
        && !local_shortcuts::reserved_for_talk(
            ShortcutBinding {
                virtual_key: 0x0d,
                control: press.modifiers.control(),
                alt: press.modifiers.alt(),
                shift: press.modifiers.shift(),
            },
            talk,
        )
}

pub(super) fn reply_quote<'a>(
    original: Option<&'a RoomMessage>,
    copy: ChatActionsCopy,
    loading: bool,
) -> Element<'a, Message> {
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
    } else if loading {
        quote = quote.push(text("…").size(12));
    } else {
        quote = quote.push(text((copy.error)(&ChatActionError::Unavailable)).size(12));
    }
    let action = original
        .filter(|message| !message.deleted)
        .map(|message| Message::Jump(message.into(), message.channel));
    button(quote)
        .style(appearance::link)
        .padding([2, 0])
        .on_press_maybe(action)
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use campfire_application::chat::room_actions::ChatContext;
    use iced::keyboard::{
        Modifiers,
        key::{Code, Physical},
    };

    fn target() -> MessageTarget {
        MessageTarget {
            author_id: "author".into(),
            message_id: "original".into(),
        }
    }

    fn original() -> RoomMessage {
        RoomMessage {
            author_id: "author".into(),
            id: "original".into(),
            author: "Друг".into(),
            text: "Старая запись из архива".into(),
            media: None,
            media_payload: None,
            timestamp: 100,
            edited: false,
            channel: Default::default(),
            own: false,
            deleted: false,
            editable: false,
            reply_to: None,
            reactions: Vec::new(),
            attachments: Vec::new(),
        }
    }

    #[test]
    fn visible_quotes_do_not_read_disk_or_rescan_an_unchanged_timeline() {
        let mut state = State {
            context_loaded: true,
            ..State::default()
        };
        let source = original();
        let reply = RoomMessage {
            id: "reply".into(),
            reply_to: Some(target()),
            ..original()
        };
        let rows = [source, reply];
        state.refresh_context_with(10, rows.iter(), |_| panic!("source is on screen"));
        state.refresh_context_with(
            10,
            rows.iter().inspect(|_| panic!("unchanged timeline")),
            |_| unreachable!(),
        );
        let mut requested = Vec::new();
        state.refresh_context_with(11, rows[1..].iter(), |action| {
            let ChatAction::LoadContext { targets, .. } = action else {
                unreachable!()
            };
            requested = targets;
            Ok(())
        });
        assert_eq!(requested, vec![target()]);
    }

    #[test]
    fn revisions_preserve_scroll_anchors_and_do_not_resurface_archived_messages() {
        use super::super::{
            chat::reply_sources,
            timeline::{Arrival, Timeline},
        };
        let mut timeline = Timeline::default();
        let mut recent = std::collections::VecDeque::new();
        let zone = jiff::tz::TimeZone::UTC;
        let mut other = original();
        other.author_id = "other".into();
        other.text = "Другая запись".into();
        timeline.apply_message(&mut recent, original(), Arrival::Received, &zone, &[]);
        timeline.apply_message(&mut recent, other, Arrival::Received, &zone, &[]);
        let anchor = recent[0].widget_id.clone();
        let mut edited = original();
        edited.timestamp += 1;
        edited.text = "Правка".into();
        edited.edited = true;
        timeline.apply_message(&mut recent, edited.clone(), Arrival::Revision, &zone, &[]);
        assert_eq!(recent[0].widget_id, anchor);
        let replies = reply_sources(recent.iter().map(|row| &row.message));
        assert_eq!(replies[&("author", "original")].text, "Правка");
        assert_eq!(replies[&("other", "original")].text, "Другая запись");
        recent.pop_front();
        timeline.apply_message(&mut recent, edited.clone(), Arrival::Revision, &zone, &[]);
        edited.deleted = true;
        edited.text.clear();
        timeline.apply_message(&mut recent, edited, Arrival::Revision, &zone, &[]);
        assert_eq!(recent.len(), 1);
        assert_eq!(recent[0].message.text, "Другая запись");
    }

    #[test]
    fn referenced_original_and_personal_pin_survive_context_and_live_changes() {
        let mut state = State {
            loading_context: Some(1),
            ..State::default()
        };
        state.complete(Ok(ChatActionResult::Context {
            ticket: 1,
            result: Ok(ChatContext {
                personal_pins: vec![target()],
                references: vec![PinPreview {
                    target: target(),
                    message: Some(original()),
                }],
            }),
        }));
        assert_eq!(
            state.original(&target()).unwrap().text,
            "Старая запись из архива"
        );
        assert!(state.personally_pinned(&original()));
        let mut changed = original();
        changed.text = "Исправлено".into();
        changed.edited = true;
        state.message_changed(&changed);
        assert!(state.original(&target()).unwrap().edited);
        let action = state.update(Message::Pin {
            scope: PinScope::Personal,
            target: target(),
            pinned: false,
        });
        assert!(matches!(
            action,
            Some(ChatAction::SetPin { pinned: false, .. })
        ));
        state.complete(Ok(ChatActionResult::PinChanged {
            scope: PinScope::Personal,
            target: target(),
            pinned: false,
        }));
        assert!(!state.personally_pinned(&original()));
        changed.deleted = true;
        state.message_changed(&changed);
        assert!(state.original(&target()).is_none());
    }

    #[test]
    fn menu_reopens_at_the_new_cursor_and_dismissal_preserves_reply() {
        let mut state = State::default();
        state.update(Message::Reply {
            target: target(),
            author: "Друг".into(),
        });
        for anchor in [Point::new(10.0, 20.0), Point::new(800.0, 600.0)] {
            state.update(Message::OpenMenu {
                target: target(),
                anchor,
            });
            assert_eq!(state.menu_anchor(), Some(anchor));
            assert_eq!(state.menu_target(), Some(&target()));
        }
        state.update(Message::DismissMenu);
        assert!(state.menu_target().is_none());
        assert_eq!(state.reply_target(), Some(target()));
    }

    #[test]
    fn editing_submit_requires_focused_editor_and_yields_to_push_to_talk() {
        let mut press = text_editor::KeyPress {
            key: Key::Named(Named::Enter),
            modified_key: Key::Named(Named::Enter),
            physical_key: Physical::Code(Code::Enter),
            modifiers: Modifiers::CTRL,
            text: None,
            status: text_editor::Status::Active,
        };
        assert!(!edit_submit_allowed(&press, None));
        press.status = text_editor::Status::Focused { is_hovered: true };
        assert!(edit_submit_allowed(&press, None));
        assert!(!edit_submit_allowed(
            &press,
            Some(TalkShortcut {
                virtual_key: 0xa3,
                ..TalkShortcut::default()
            })
        ));
        assert!(edit_submit_allowed(&press, Some(TalkShortcut::default())));
    }

    #[test]
    fn failed_original_read_does_not_cache_a_false_missing_message() {
        let mut state = State {
            loading_context: Some(1),
            ..State::default()
        };
        state.complete(Ok(ChatActionResult::Context {
            ticket: 1,
            result: Err(ChatActionError::Persist),
        }));
        assert!(!state.context_loaded);
        assert!(!state.references.contains_key(&target()));
        assert!(state.needs_context_retry());
        assert!(
            !state.needs_pin_refresh(),
            "retrying a read must not start a fast poll"
        );
        state.loading_context = Some(2);
        assert!(!state.needs_context_retry());
        assert!(!state.is_busy());
    }

    #[test]
    fn archived_context_does_not_block_actions_or_complete_an_unrelated_change() {
        let mut state = State {
            loading_context: Some(2),
            ..State::default()
        };
        assert!(
            !state.is_busy(),
            "reading old reply references must not block room navigation"
        );
        state.update(Message::OpenMenu {
            target: target(),
            anchor: Point::new(25.0, 40.0),
        });
        assert!(state.menu_target().is_some());
        state.update(Message::Edit {
            target: target(),
            text: "changed".into(),
        });
        assert!(matches!(
            state.update(Message::Submit),
            Some(ChatAction::Edit { .. })
        ));
        state.complete(Ok(ChatActionResult::Context {
            ticket: 2,
            result: Err(ChatActionError::Persist),
        }));
        assert!(
            state.is_busy(),
            "a background failure must not finish the pending edit"
        );
        assert!(state.dialog_open());
        state.complete(Ok(ChatActionResult::Changed));
        assert!(!state.is_busy());
        assert!(!state.dialog_open());
    }

    #[test]
    fn a_late_context_from_a_replaced_room_cannot_replace_current_pins() {
        let mut state = State {
            loading_context: Some(3),
            ..State::default()
        };
        state.complete(Ok(ChatActionResult::Context {
            ticket: 2,
            result: Ok(ChatContext {
                personal_pins: vec![target()],
                references: vec![],
            }),
        }));
        assert_eq!(state.loading_context, Some(3));
        assert!(!state.personally_pinned(&original()));
        assert!(!state.context_loaded);
    }

    #[test]
    fn an_open_context_menu_allows_initial_pin_loading_and_a_failed_read_retry() {
        let mut state = State::default();
        let anchor = Point::new(30.0, 40.0);
        state.update(Message::OpenMenu {
            target: target(),
            anchor,
        });
        let mut request = None;
        state.refresh_context_with(1, std::iter::empty(), |action| {
            request = Some(action);
            Ok(())
        });
        let Some(ChatAction::LoadContext { ticket, targets }) = request else {
            panic!("the open menu must not prevent initial personal pin loading");
        };
        assert!(targets.is_empty());
        assert!(!state.is_busy());
        state.complete(Ok(ChatActionResult::Context {
            ticket,
            result: Err(ChatActionError::Persist),
        }));
        state.context_retry = Some(Instant::now());
        let mut retry = None;
        state.refresh_context_with(1, std::iter::empty(), |action| {
            retry = Some(action);
            Ok(())
        });
        let Some(ChatAction::LoadContext {
            ticket: retry_ticket,
            ..
        }) = retry
        else {
            panic!("an archive failure must retry while its menu remains open");
        };
        assert_ne!(ticket, retry_ticket);
        state.complete(Ok(ChatActionResult::Context {
            ticket: retry_ticket,
            result: Ok(ChatContext {
                personal_pins: vec![target()],
                references: vec![],
            }),
        }));
        assert!(state.personally_pinned(&original()));
        assert_eq!(state.menu_target(), Some(&target()));
        assert_eq!(state.menu_anchor(), Some(anchor));
        assert!(!state.needs_pin_refresh());
        assert!(!state.needs_context_retry());
    }
}
