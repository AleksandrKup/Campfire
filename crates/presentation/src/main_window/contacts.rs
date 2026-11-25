//! Friend list and private text conversations in the main window.

use campfire_application::contacts::{
    ContactId, Delivery, Entry, Error, Event, Friend, MAX_TEXT_BYTES, Request, Workspace,
};
use iced::{
    Element, Length, Subscription, Task,
    keyboard::{Key, key::Named},
    widget::{button, column, container, row, scrollable, space, text, text_editor},
};
use std::collections::HashSet;

const MESSAGES_PER_PAGE: usize = 80;

#[derive(Clone, Copy)]
pub struct ContactsCopy {
    pub friends: &'static str,
    pub close: &'static str,
    pub no_friends: &'static str,
    pub direct_messages: &'static str,
    pub choose_friend: &'static str,
    pub loading: &'static str,
    pub no_messages: &'static str,
    pub draft: &'static str,
    pub send: &'static str,
    pub sending: &'static str,
    pub you: &'static str,
    pub online: &'static str,
    pub offline: &'static str,
    pub awaiting_delivery: &'static str,
    pub retry: &'static str,
    pub message_too_long: &'static str,
    pub queue_unavailable: &'static str,
    pub history_failed: &'static str,
    pub send_failed: &'static str,
    pub older: &'static str,
    pub newer: &'static str,
}

#[derive(Clone, Debug)]
pub(super) enum Message {
    Open,
    Close,
    Select(ContactId),
    Reload(ContactId),
    Edit(text_editor::Action),
    Send,
    Retry(usize),
    Older,
    Newer,
}

#[derive(Default)]
pub(super) struct Panel {
    open: bool,
    friends: Vec<Friend>,
    online: HashSet<ContactId>,
    unread: HashSet<ContactId>,
    conversation: Option<Conversation>,
    error: Option<Error>,
}

struct Conversation {
    contact: ContactId,
    entries: Vec<Entry>,
    loading: bool,
    read_failed: bool,
    sending: Option<SendKind>,
    draft: text_editor::Content,
    draft_state: DraftState,
    page: usize,
}

#[derive(Clone, Copy)]
enum SendKind {
    Draft,
    Retry,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DraftState {
    Empty,
    TooLong,
    Ready,
}

impl Conversation {
    fn new(contact: ContactId) -> Self {
        Self {
            contact,
            entries: Vec::new(),
            loading: true,
            read_failed: false,
            sending: None,
            draft: text_editor::Content::new(),
            draft_state: DraftState::Empty,
            page: 0,
        }
    }

    fn busy(&self) -> bool {
        self.loading || self.sending.is_some()
    }

    fn apply_entry(&mut self, entry: Entry) {
        match self
            .entries
            .iter_mut()
            .find(|saved| saved.same_message(&entry))
        {
            Some(saved) if saved.delivery != Delivery::Delivered => *saved = entry,
            Some(_) => {}
            None => self.entries.push(entry),
        }
    }

    fn edit(&mut self, action: text_editor::Action) {
        let changed = action.is_edit();
        self.draft.perform(action);
        if changed {
            let text = self.draft.text();
            let trimmed = text.trim();
            self.draft_state = if trimmed.is_empty() {
                DraftState::Empty
            } else if trimmed.len() > MAX_TEXT_BYTES {
                DraftState::TooLong
            } else {
                DraftState::Ready
            };
        }
    }
}

impl Panel {
    pub(super) fn is_open(&self) -> bool {
        self.open
    }

    pub(super) fn update(
        &mut self,
        workspace: &mut impl Workspace,
        message: Message,
    ) -> Task<Message> {
        match message {
            Message::Open => {
                self.open = true;
                if let Some(conversation) = &self.conversation {
                    self.unread.remove(&conversation.contact);
                }
            }
            Message::Close => self.open = false,
            _ if !self.open => {}
            Message::Select(contact) | Message::Reload(contact) => {
                let can_open = self.friends.iter().any(|friend| friend.id == contact)
                    && self.conversation.as_ref().is_none_or(|current| {
                        !current.busy() && (current.contact != contact || current.read_failed)
                    });
                if can_open {
                    match workspace.try_contact_request(Request::ReadHistory(contact)) {
                        Ok(()) => {
                            self.error = None;
                            self.unread.remove(&contact);
                            self.conversation = Some(Conversation::new(contact));
                        }
                        Err(error) => self.error = Some(Error::Queue(error)),
                    }
                }
            }
            message => {
                let Some(conversation) = self.conversation.as_mut() else {
                    return Task::none();
                };
                if conversation.busy() {
                    return Task::none();
                }
                let contact = conversation.contact;
                let request = match message {
                    Message::Edit(action) => {
                        conversation.edit(action);
                        None
                    }
                    Message::Send if conversation.draft_state == DraftState::Ready => Some((
                        Request::Send {
                            contact,
                            text: conversation.draft.text(),
                        },
                        SendKind::Draft,
                    )),
                    Message::Retry(index) => conversation
                        .entries
                        .get(index)
                        .filter(|entry| entry.delivery == Delivery::Pending)
                        .map(|entry| {
                            (
                                Request::Retry {
                                    contact,
                                    message: entry.message.clone(),
                                },
                                SendKind::Retry,
                            )
                        }),
                    Message::Older => {
                        if (conversation.page + 1) * MESSAGES_PER_PAGE < conversation.entries.len()
                        {
                            conversation.page += 1;
                        }
                        None
                    }
                    Message::Newer => {
                        conversation.page = conversation.page.saturating_sub(1);
                        None
                    }
                    _ => None,
                };
                if let Some((request, kind)) = request {
                    match workspace.try_contact_request(request) {
                        Ok(()) => {
                            conversation.sending = Some(kind);
                            self.error = None;
                        }
                        Err(error) => self.error = Some(Error::Queue(error)),
                    }
                }
            }
        }
        Task::none()
    }

    pub(super) fn apply(&mut self, event: Event) {
        match event {
            Event::Friends(friends) => self.friends = friends,
            Event::Online { contact, online } => {
                if online {
                    self.online.insert(contact);
                } else {
                    self.online.remove(&contact);
                }
            }
            Event::History { contact, entries } => {
                if let Some(conversation) = self
                    .conversation
                    .as_mut()
                    .filter(|conversation| conversation.contact == contact)
                {
                    conversation.loading = false;
                    match entries {
                        Ok(entries) => {
                            let live = std::mem::replace(&mut conversation.entries, entries);
                            for entry in live {
                                conversation.apply_entry(entry);
                            }
                        }
                        Err(error) => {
                            conversation.read_failed = true;
                            self.error = Some(error);
                        }
                    }
                }
            }
            Event::Received { contact, entry } => {
                if let Some(conversation) = self
                    .conversation
                    .as_mut()
                    .filter(|conversation| conversation.contact == contact)
                {
                    conversation.apply_entry(entry);
                    if !self.open || conversation.page != 0 {
                        self.unread.insert(contact);
                    }
                } else {
                    self.unread.insert(contact);
                }
            }
            Event::Sent { contact, entry } => {
                if let Some(conversation) = self
                    .conversation
                    .as_mut()
                    .filter(|conversation| conversation.contact == contact)
                {
                    let kind = conversation.sending.take();
                    match entry {
                        Ok(entry) => {
                            conversation.apply_entry(entry);
                            if matches!(kind, Some(SendKind::Draft)) {
                                conversation.draft = text_editor::Content::new();
                                conversation.draft_state = DraftState::Empty;
                                conversation.page = 0;
                            }
                        }
                        Err(error) => self.error = Some(error),
                    }
                }
            }
        }
    }

    pub(super) fn view(&self, copy: ContactsCopy) -> Element<'_, Message> {
        let enabled = self
            .conversation
            .as_ref()
            .is_none_or(|conversation| !conversation.busy());
        let mut friends = column![].spacing(6);
        if self.friends.is_empty() {
            friends = friends.push(text(copy.no_friends));
        }
        for friend in &self.friends {
            let online = self.online.contains(&friend.id);
            let selected = self
                .conversation
                .as_ref()
                .is_some_and(|conversation| conversation.contact == friend.id);
            let highlighted = selected || self.unread.contains(&friend.id);
            friends = friends.push(
                button(
                    column![
                        text(&friend.name),
                        text(if online { copy.online } else { copy.offline }).size(13)
                    ]
                    .spacing(3),
                )
                .style(if highlighted {
                    button::primary
                } else {
                    button::secondary
                })
                .on_press_maybe((enabled && !selected).then_some(Message::Select(friend.id)))
                .width(Length::Fill),
            );
        }

        let header = row![
            text(copy.friends).size(24),
            space::horizontal(),
            button(copy.close).on_press(Message::Close)
        ]
        .align_y(iced::Alignment::Center);
        let mut page = column![
            header,
            row![
                scrollable(friends).width(236).height(Length::Fill),
                container(self.conversation_view(copy))
                    .width(Length::Fill)
                    .height(Length::Fill),
            ]
            .spacing(20)
            .height(Length::Fill),
        ]
        .spacing(12)
        .width(Length::Fill)
        .height(Length::Fill);
        if let Some(error) = self.error {
            page = page.push(text(match error {
                Error::Queue(_) => copy.queue_unavailable,
                Error::ReadHistory => copy.history_failed,
                Error::ContactUnavailable | Error::InvalidMessage | Error::Send => copy.send_failed,
            }));
        }
        container(page)
            .padding(20)
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
    }

    fn conversation_view(&self, copy: ContactsCopy) -> Element<'_, Message> {
        let Some(conversation) = &self.conversation else {
            return container(text(copy.choose_friend))
                .center(Length::Fill)
                .into();
        };
        let name = self
            .friends
            .iter()
            .find(|friend| friend.id == conversation.contact)
            .map_or(copy.direct_messages, |friend| friend.name.as_str());
        let mut page = column![text(name).size(22)].spacing(10);
        if conversation.read_failed {
            page = page.push(button(copy.retry).on_press(Message::Reload(conversation.contact)));
        }
        let review_end = conversation
            .entries
            .len()
            .saturating_sub(conversation.page * MESSAGES_PER_PAGE);
        let review_start = review_end.saturating_sub(MESSAGES_PER_PAGE);
        let mut history = column![].spacing(10).padding([0, 10]);
        if conversation.loading {
            history = history.push(text(copy.loading));
        } else if conversation.entries.is_empty() && !conversation.read_failed {
            history = history.push(text(copy.no_messages));
        }
        for (index, entry) in conversation.entries[review_start..review_end]
            .iter()
            .enumerate()
        {
            let author = if entry.delivery == Delivery::Received {
                name
            } else {
                copy.you
            };
            history = history
                .push(text(author).size(14))
                .push(text(&entry.message.text));
            if entry.delivery == Delivery::Pending {
                history = history.push(
                    row![
                        text(copy.awaiting_delivery).size(14),
                        button(copy.retry).on_press_maybe(
                            (!conversation.busy()).then_some(Message::Retry(review_start + index))
                        ),
                    ]
                    .spacing(8)
                    .align_y(iced::Alignment::Center),
                );
            }
        }
        if review_start > 0 || conversation.page > 0 {
            page = page.push(
                row![
                    button(copy.older).on_press_maybe((review_start > 0).then_some(Message::Older)),
                    button(copy.newer)
                        .on_press_maybe((conversation.page > 0).then_some(Message::Newer)),
                ]
                .spacing(8),
            );
        }
        let mut draft = text_editor(&conversation.draft)
            .placeholder(copy.draft)
            .height(88)
            .key_binding(|press| {
                if press.key == Key::Named(Named::Enter) && press.modifiers.command() {
                    return Some(text_editor::Binding::Custom(Message::Send));
                }
                text_editor::Binding::from_key_press(press)
            });
        if !conversation.busy() {
            draft = draft.on_action(Message::Edit);
        }
        if conversation.draft_state == DraftState::TooLong {
            page = page.push(text(copy.message_too_long));
        }
        let ready = !conversation.busy() && conversation.draft_state == DraftState::Ready;
        page.push(scrollable(history).anchor_bottom().height(Length::Fill))
            .push(draft)
            .push(
                button(if conversation.sending.is_some() {
                    copy.sending
                } else {
                    copy.send
                })
                .on_press_maybe(ready.then_some(Message::Send)),
            )
            .height(Length::Fill)
            .into()
    }
}

pub(super) fn shortcuts() -> Subscription<Message> {
    iced::event::listen_with(|event, _, _| match event {
        iced::Event::Keyboard(iced::keyboard::Event::KeyPressed {
            key: Key::Named(Named::Escape),
            repeat: false,
            ..
        }) => Some(Message::Close),
        _ => None,
    })
}
