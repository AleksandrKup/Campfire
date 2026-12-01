//! Friend list and private text conversations in the main window.

use super::appearance;
use crate::localization::tr;
pub(super) use campfire_application::contacts::ManagementRequest;
use campfire_application::contacts::{
    ContactId, Delivery, Direction, Entry, Error, Event, Friend, FriendRequest, MAX_TEXT_BYTES,
    Request, Workspace,
};
use campfire_application::{
    profile::{
        preferences::FriendFilter,
        status::{Mode, ProfilePresence},
    },
    room::library,
};
use iced::{
    Alignment, Color, Element, Font, Length, Task, font,
    keyboard::{Key, key::Named},
    widget::{
        button, column, container, responsive, row, scrollable, space, text, text_editor,
        text_input, tooltip,
    },
};
use std::collections::{HashMap, HashSet};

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
    pub add_friend: &'static str,
    pub friend_request: &'static str,
    pub incoming: &'static str,
    pub outgoing: &'static str,
    pub accept: &'static str,
    pub decline: &'static str,
    pub cancel_request: &'static str,
    pub remove_friend: &'static str,
    pub block: &'static str,
    pub unblock: &'static str,
    pub cancel: &'static str,
    pub remove_title: &'static str,
    pub block_title: &'static str,
    pub remove_hint: &'static str,
    pub block_hint: &'static str,
    pub preservation_hint: &'static str,
    pub room_member_key: &'static str,
    pub contact_key: &'static str,
    pub saved_room: &'static str,
    pub waiting_for_room: &'static str,
    pub open_room: &'static str,
    pub management_saved: &'static str,
    pub blocked_contacts: fn(usize) -> String,
    pub requests: fn(usize) -> String,
    pub management_error: fn(Error) -> &'static str,
}

#[derive(Clone, Debug)]
pub(super) enum Message {
    Web(super::chat_web::Action),
    Open,
    Close,
    Select(ContactId),
    Reload(ContactId),
    Edit(text_editor::Action),
    Send,
    Retry(usize),
    Older,
    Newer,
    Manage(ManagementRequest),
    ConfirmRemoval { contact: ContactId, block: bool },
    ApplyRemoval,
    CancelRemoval,
    ToggleConversationActions,
    BackToFriends,
    OpenRoom(String),
    Call(ContactId),
    MissedCalls,
    Search(String),
    Library(library::Request),
}

#[derive(Clone, Copy)]
pub(super) struct LibraryView<'a> {
    pub copy: super::LibraryCopy,
    pub preferences: &'a library::Preferences,
    pub pending: bool,
    pub members: &'a [campfire_application::contacts::RoomParticipant],
    pub playing: fn(&str) -> String,
}

#[derive(Default)]
pub(super) struct Panel {
    open: bool,
    friends: Vec<Friend>,
    search: String,
    avatars: std::collections::HashMap<String, appearance::DisplayAvatar>,
    online: HashSet<ContactId>,
    presence: HashMap<ContactId, ProfilePresence>,
    unread: HashSet<ContactId>,
    conversation: Option<Conversation>,
    show_friend_list: bool,
    error: Option<Error>,
    requests: Vec<FriendRequest>,
    blocked: Vec<Friend>,
    managing: bool,
    management_result: Option<Result<(), Error>>,
    removal: Option<Removal>,
}

#[derive(Clone, Copy)]
struct Removal {
    contact: ContactId,
    block: bool,
}

struct DisplayedEntry {
    entry: Entry,
    body: super::chat_web::Formatted,
}
impl From<Entry> for DisplayedEntry {
    fn from(entry: Entry) -> Self {
        let body = super::chat_web::Formatted::parse(&entry.message.text);
        Self { entry, body }
    }
}

struct Conversation {
    contact: ContactId,
    entries: Vec<DisplayedEntry>,
    loading: bool,
    read_failed: bool,
    sending: Option<SendKind>,
    draft: text_editor::Content,
    draft_state: DraftState,
    page: usize,
    actions_open: bool,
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
            actions_open: false,
        }
    }

    fn busy(&self) -> bool {
        self.loading || self.sending.is_some()
    }

    fn apply_entry(&mut self, entry: Entry) {
        match self
            .entries
            .iter_mut()
            .find(|saved| saved.entry.same_message(&entry))
        {
            Some(saved) if saved.entry.delivery != Delivery::Delivered => *saved = entry.into(),
            Some(_) => {}
            None => self.entries.push(entry.into()),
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
    pub(super) fn room_avatar(&self, peer: &str) -> Option<&appearance::DisplayAvatar> {
        self.avatars.get(peer)
    }

    pub(super) fn is_online(&self, contact: &ContactId) -> bool {
        self.online.contains(contact)
    }

    pub(super) fn online_friends(&self) -> impl Iterator<Item = &Friend> {
        self.friends
            .iter()
            .filter(|friend| self.is_online(&friend.id))
    }

    pub(super) fn close_page(&mut self) {
        self.open = false;
        self.removal = None;
        if let Some(conversation) = &mut self.conversation {
            conversation.actions_open = false;
        }
    }

    pub(super) fn is_open(&self) -> bool {
        self.open
    }

    pub(super) fn shows_conversation(&self, contact: &ContactId) -> bool {
        self.open
            && !self.show_friend_list
            && self
                .conversation
                .as_ref()
                .is_some_and(|conversation| &conversation.contact == contact)
    }

    pub(super) fn incoming_request_count(&self) -> usize {
        self.requests
            .iter()
            .filter(|request| request.direction == Direction::Incoming)
            .count()
    }

    pub(super) fn update(
        &mut self,
        workspace: &mut impl Workspace,
        message: Message,
    ) -> Task<Message> {
        match message {
            Message::Open => {
                self.open = true;
                if let Some(conversation) = &self.conversation
                    && !self.show_friend_list
                {
                    self.unread.remove(&conversation.contact);
                }
            }
            Message::Close => {
                if self.removal.take().is_none() {
                    self.close_page();
                }
            }
            Message::Manage(request @ ManagementRequest::Add { .. }) if !self.open => {
                self.open = true;
                self.manage(workspace, request);
            }
            _ if !self.open => {}
            Message::Manage(request) => self.manage(workspace, request),
            Message::ConfirmRemoval { contact, block }
                if !self.managing
                    && self
                        .conversation
                        .as_ref()
                        .is_some_and(|current| current.contact == contact) =>
            {
                self.removal = Some(Removal { contact, block });
                self.management_result = None;
                if let Some(conversation) = &mut self.conversation {
                    conversation.actions_open = false;
                }
            }
            Message::ToggleConversationActions => {
                if let Some(conversation) = &mut self.conversation {
                    conversation.actions_open = !conversation.actions_open;
                }
            }
            Message::BackToFriends if self.removal.is_none() => {
                self.show_friend_list = true;
                if let Some(conversation) = &mut self.conversation {
                    conversation.actions_open = false;
                }
            }
            Message::ApplyRemoval => {
                if let Some(removal) = self.removal.take() {
                    self.manage(
                        workspace,
                        if removal.block {
                            ManagementRequest::Block(removal.contact)
                        } else {
                            ManagementRequest::Remove(removal.contact)
                        },
                    );
                }
            }
            Message::CancelRemoval => self.removal = None,
            Message::Search(search) => self.search = search,
            Message::Web(_)
            | Message::OpenRoom(_)
            | Message::Call(_)
            | Message::MissedCalls
            | Message::Library(_) => {}
            Message::Select(contact)
                if self.removal.is_none()
                    && self.conversation.as_ref().is_some_and(|current| {
                        current.contact == contact && !current.read_failed
                    }) =>
            {
                self.show_friend_list = false;
                self.unread.remove(&contact);
            }
            Message::Select(contact) | Message::Reload(contact) => {
                let can_open = self.removal.is_none()
                    && self.friends.iter().any(|friend| friend.id == contact)
                    && self.conversation.as_ref().is_none_or(|current| {
                        !current.busy() && (current.contact != contact || current.read_failed)
                    });
                if can_open {
                    match workspace.try_contact_request(Request::ReadHistory(contact)) {
                        Ok(()) => {
                            self.error = None;
                            self.unread.remove(&contact);
                            self.conversation = Some(Conversation::new(contact));
                            self.show_friend_list = false;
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
                        .map(|displayed| &displayed.entry)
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
            Event::Friends(mut friends) => {
                let mut previous = std::mem::take(&mut self.avatars);
                self.avatars = friends
                    .iter_mut()
                    .filter_map(|friend| {
                        let avatar = friend.avatar.take()?;
                        let handle = previous
                            .remove(&friend.room_peer)
                            .filter(|image| image.same_source(&avatar))
                            .unwrap_or_else(|| avatar.into());
                        Some((friend.room_peer.clone(), handle))
                    })
                    .collect();
                let has_friend = |contact| friends.iter().any(|friend| friend.id == contact);
                self.online.retain(|contact| has_friend(*contact));
                self.presence.retain(|contact, _| has_friend(*contact));
                self.unread.retain(|contact| has_friend(*contact));
                if self
                    .conversation
                    .as_ref()
                    .is_some_and(|current| !has_friend(current.contact))
                {
                    self.conversation = None;
                }
                if self
                    .removal
                    .is_some_and(|removal| !has_friend(removal.contact))
                {
                    self.removal = None;
                }
                self.friends = friends;
            }
            Event::Management { requests, blocked } => {
                self.requests = requests;
                self.blocked = blocked;
            }
            Event::Managed(result) => {
                self.managing = false;
                self.management_result = Some(result);
            }
            Event::Online {
                contact,
                online,
                presence,
            } => {
                self.presence.insert(contact, presence);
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
                            let live = std::mem::replace(
                                &mut conversation.entries,
                                entries.into_iter().map(DisplayedEntry::from).collect(),
                            );
                            for entry in live {
                                conversation.apply_entry(entry.entry);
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
                    if !self.open || self.show_friend_list || conversation.page != 0 {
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

    fn manage(&mut self, workspace: &mut impl Workspace, request: ManagementRequest) {
        if self.managing {
            return;
        }
        self.management_result = None;
        match workspace.try_contact_request(Request::Manage(request)) {
            Ok(()) => self.managing = true,
            Err(error) => self.management_result = Some(Err(Error::Queue(error))),
        }
    }

    pub(super) fn view<'a>(
        &'a self,
        copy: ContactsCopy,
        call_label: &'static str,
        missed_label: &'static str,
        web: &'a super::chat_web::Panel,
        library: LibraryView<'a>,
    ) -> Element<'a, Message> {
        responsive(move |size| {
            self.view_at_width(copy, call_label, missed_label, web, library, size.width)
        })
        .into()
    }

    fn view_at_width<'a>(
        &'a self,
        copy: ContactsCopy,
        call_label: &'static str,
        missed_label: &'static str,
        web: &'a super::chat_web::Panel,
        library: LibraryView<'a>,
        width: f32,
    ) -> Element<'a, Message> {
        let enabled = self.removal.is_none()
            && self
                .conversation
                .as_ref()
                .is_none_or(|conversation| !conversation.busy());
        let show_conversation = self.conversation.is_some() && !self.show_friend_list;
        let split = show_conversation && width >= 760.0;
        let padding = if width >= 600.0 { 24 } else { 12 };
        let list_width = (width * 0.34).clamp(244.0, 360.0);
        let show_call_label = !split && width >= 470.0;
        let mut friends = column![].spacing(8).width(Length::Fill);
        if !self.requests.is_empty() {
            friends = friends.push(self.requests_view(copy));
        }
        let effective_online: HashSet<_> = self
            .friends
            .iter()
            .filter(|friend| {
                self.online.contains(&friend.id)
                    || (self.presence.get(&friend.id).is_none_or(|presence| {
                        presence.mode != campfire_application::profile::status::Mode::Invisible
                    }) && library
                        .members
                        .iter()
                        .any(|member| !member.local && member.id == friend.room_peer))
            })
            .map(|friend| friend.id)
            .collect();
        let visible = visible_friends(
            &self.friends,
            &effective_online,
            library.preferences,
            &self.search,
        );
        if self.friends.is_empty() {
            if self.requests.is_empty() {
                friends = friends.push(empty_list(copy.no_friends));
            }
        } else if visible.is_empty() {
            friends = friends.push(empty_list(library.copy.no_friends_found));
        }
        for friend in visible {
            let online = effective_online.contains(&friend.id);
            let favorite = library.preferences.favorite_friends.contains(&friend.id);
            let presence = if self.online.contains(&friend.id) {
                self.presence.get(&friend.id)
            } else if online {
                library
                    .members
                    .iter()
                    .find(|member| !member.local && member.id == friend.room_peer)
                    .map(|member| &member.presence)
            } else {
                None
            };
            let selected = show_conversation
                && self
                    .conversation
                    .as_ref()
                    .is_some_and(|conversation| conversation.contact == friend.id);
            let highlighted = selected || self.unread.contains(&friend.id);
            let status_color = if online {
                presence.map_or(appearance::ONLINE, |presence| {
                    appearance::presence_color(presence.mode)
                })
            } else {
                appearance::MUTED
            };
            let status = match (online, presence.map(|presence| presence.mode)) {
                (false, _) => copy.offline,
                (true, Some(Mode::Away)) => tr!(away),
                (true, Some(Mode::DoNotDisturb)) => tr!(do_not_disturb),
                (true, _) => copy.online,
            };
            let conversation = button(
                row![
                    appearance::avatar(
                        &friend.room_peer,
                        &friend.name,
                        self.room_avatar(&friend.room_peer),
                        40.0
                    ),
                    column![
                        text(&friend.name)
                            .size(15)
                            .color(appearance::TEXT)
                            .font(Font {
                                weight: font::Weight::Semibold,
                                ..Font::DEFAULT
                            })
                            .wrapping(text::Wrapping::WordOrGlyph),
                        row![
                            status_dot(status_color),
                            text(status).size(12).color(status_color)
                        ]
                        .spacing(6)
                        .align_y(Alignment::Center)
                    ]
                    .extend(
                        presence
                            .and_then(|presence| presence.activity.as_deref())
                            .map(|name| metadata((library.playing)(name)).into())
                    )
                    .extend(
                        presence
                            .filter(|presence| !presence.status.is_empty())
                            .map(|presence| metadata(&presence.status).into())
                    )
                    .spacing(4)
                    .width(Length::Fill),
                ]
                .spacing(12)
                .align_y(Alignment::Center),
            )
            .style(if highlighted {
                appearance::selected
            } else {
                appearance::link
            })
            .on_press_maybe((enabled && !selected).then_some(Message::Select(friend.id)))
            .padding([8, 10])
            .width(Length::Fill);
            let call = (enabled && online).then_some(Message::Call(friend.id));
            let call_button = if show_call_label {
                button(
                    row![
                        appearance::icon(
                            appearance::Icon::Phone,
                            16.0,
                            if call.is_some() {
                                appearance::ONLINE
                            } else {
                                appearance::MUTED
                            }
                        ),
                        text(call_label).size(13),
                    ]
                    .align_y(Alignment::Center)
                    .spacing(6),
                )
                .padding([8, 10])
                .style(appearance::quiet)
                .on_press_maybe(call)
                .into()
            } else {
                appearance::icon_button(
                    appearance::Icon::Phone,
                    appearance::ONLINE,
                    call_label,
                    call,
                )
            };
            friends = friends.push(
                container(
                    row![
                        conversation,
                        tooltip(
                            button(
                                container(text(if favorite { "★" } else { "☆" }).size(18))
                                    .center(32)
                            )
                            .padding(0)
                            .style(if favorite {
                                appearance::selected_tab
                            } else {
                                appearance::link
                            })
                            .on_press_maybe(
                                (enabled && !library.pending).then_some(Message::Library(
                                    library::Request::ToggleFriendFavorite(friend.id)
                                ))
                            ),
                            text(if favorite {
                                library.copy.remove_favorite
                            } else {
                                library.copy.add_favorite
                            }),
                            tooltip::Position::Top,
                        ),
                        call_button
                    ]
                    .align_y(Alignment::Center)
                    .spacing(6),
                )
                .padding(4)
                .width(Length::Fill)
                .style(|theme| appearance::card(theme, 12.0)),
            );
        }
        if !self.blocked.is_empty() {
            friends = friends.push(text((copy.blocked_contacts)(self.blocked.len())).size(17));
            for friend in &self.blocked {
                friends = friends.push(
                    row![
                        text(&friend.name)
                            .width(Length::Fill)
                            .wrapping(text::Wrapping::WordOrGlyph),
                        button(copy.unblock)
                            .style(appearance::quiet)
                            .on_press_maybe(
                                (!self.managing && self.removal.is_none()).then_some(
                                    Message::Manage(ManagementRequest::Unblock(friend.id))
                                )
                            ),
                    ]
                    .spacing(6)
                    .align_y(iced::Alignment::Center),
                );
            }
        }

        let missed_calls = if width >= 470.0 {
            button(text(missed_label).size(13))
                .style(appearance::quiet)
                .padding([8, 12])
                .on_press(Message::MissedCalls)
                .into()
        } else {
            appearance::icon_button(
                appearance::Icon::Phone,
                appearance::TEXT,
                missed_label,
                Some(Message::MissedCalls),
            )
        };
        let header = row![
            text(copy.friends).size(25).font(Font {
                weight: font::Weight::Semibold,
                ..Font::DEFAULT
            }),
            space::horizontal(),
            missed_calls,
            appearance::icon_button(
                appearance::Icon::Close,
                appearance::MUTED,
                copy.close,
                Some(Message::Close)
            )
        ]
        .spacing(8)
        .align_y(iced::Alignment::Center);
        let list = column![
            text_input(library.copy.find_friend, &self.search)
                .style(appearance::fields::text_input)
                .padding([8, 12])
                .on_input(Message::Search),
            row([
                (FriendFilter::All, library.copy.all),
                (FriendFilter::Online, copy.online),
                (FriendFilter::Favorites, library.copy.favorites),
            ]
            .into_iter()
            .map(|(filter, label)| {
                button(text(label).size(13))
                    .padding([6, 9])
                    .style(if library.preferences.friend_filter == filter {
                        appearance::selected
                    } else {
                        appearance::quiet
                    })
                    .on_press_maybe(
                        (!library.pending && library.preferences.friend_filter != filter)
                            .then_some(Message::Library(library::Request::FriendFilter(filter))),
                    )
                    .into()
            }))
            .spacing(6)
            .wrap(),
            scrollable(friends)
                .direction(scrollable::Direction::Vertical(
                    appearance::fields::sidebar_scrollbar()
                ))
                .style(appearance::fields::scrollable)
                .height(Length::Fill),
        ]
        .spacing(10)
        .width(if split {
            Length::Fixed(list_width)
        } else {
            Length::Fill
        })
        .height(Length::Fill);
        let body: Element<'_, Message> = if split {
            row![
                list,
                container(self.conversation_view(copy, web, call_label, &effective_online, false))
                    .padding(16)
                    .style(|theme| appearance::card(theme, 12.0))
                    .width(Length::Fill)
                    .height(Length::Fill),
            ]
            .spacing(16)
            .height(Length::Fill)
            .into()
        } else if show_conversation {
            self.conversation_view(copy, web, call_label, &effective_online, true)
        } else {
            list.into()
        };
        let mut page = column![header, body]
            .spacing(14)
            .width(Length::Fill)
            .height(Length::Fill);
        if let Some(error) = self.error {
            page = page.push(text(match error {
                Error::Queue(_) => copy.queue_unavailable,
                Error::ReadHistory => copy.history_failed,
                Error::ContactUnavailable | Error::InvalidMessage | Error::Send => copy.send_failed,
                error => (copy.management_error)(error),
            }));
        }
        if let Some(result) = &self.management_result {
            page = page.push(text(match result {
                Ok(()) => copy.management_saved,
                Err(error) => (copy.management_error)(*error),
            }));
        }
        container(container(page).max_width(if split { 1280 } else { 720 }))
            .padding(padding)
            .center_x(Length::Fill)
            .height(Length::Fill)
            .into()
    }

    fn requests_view(&self, copy: ContactsCopy) -> Element<'_, Message> {
        let mut requests = column![].spacing(12);
        if !self.requests.is_empty() {
            requests = requests.push(text((copy.requests)(self.requests.len())).size(17));
        }
        let enabled = !self.managing && self.removal.is_none();
        for request in &self.requests {
            let mut entry = column![
                text(match request.direction {
                    Direction::Incoming => copy.incoming,
                    Direction::Outgoing => copy.outgoing,
                })
                .size(13),
                text(&request.name).wrapping(text::Wrapping::WordOrGlyph),
                text(request.room_name.as_deref().unwrap_or(copy.saved_room))
                    .size(13)
                    .wrapping(text::Wrapping::WordOrGlyph),
            ]
            .spacing(4);
            if request.direction == Direction::Incoming {
                entry = entry
                    .push(text(copy.room_member_key).size(13))
                    .push(
                        text(&request.room_member_key)
                            .size(13)
                            .wrapping(text::Wrapping::WordOrGlyph),
                    )
                    .push(text(copy.contact_key).size(13))
                    .push(
                        text(&request.contact_key)
                            .size(13)
                            .wrapping(text::Wrapping::WordOrGlyph),
                    )
                    .push(
                        row![
                            button(copy.accept)
                                .style(appearance::accent)
                                .on_press_maybe((enabled && request.peer_available).then(|| {
                                    Message::Manage(ManagementRequest::Accept(request.id.clone()))
                                })),
                            button(copy.decline)
                                .style(appearance::danger)
                                .on_press_maybe(enabled.then(|| Message::Manage(
                                    ManagementRequest::Decline(request.id.clone())
                                ))),
                        ]
                        .spacing(6)
                        .wrap(),
                    );
            } else {
                entry = entry.push(
                    button(copy.cancel_request)
                        .style(appearance::quiet)
                        .on_press_maybe(enabled.then(|| {
                            Message::Manage(ManagementRequest::Cancel(request.id.clone()))
                        })),
                );
            }
            if !request.peer_available {
                entry = entry.push(text(copy.waiting_for_room).size(13));
                if request.room_name.is_some() && !request.in_original_room {
                    entry = entry.push(
                        button(copy.open_room)
                            .style(appearance::quiet)
                            .on_press_maybe(
                                enabled.then(|| Message::OpenRoom(request.room_id.clone())),
                            ),
                    );
                }
            }
            requests = requests.push(
                container(entry)
                    .padding(10)
                    .width(Length::Fill)
                    .style(|theme| appearance::card(theme, 8.0)),
            );
        }
        requests.into()
    }

    fn conversation_view<'a>(
        &'a self,
        copy: ContactsCopy,
        web: &'a super::chat_web::Panel,
        call_label: &'static str,
        online: &HashSet<ContactId>,
        show_back: bool,
    ) -> Element<'a, Message> {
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
        let mut page = column![
            row![
                show_back.then(|| appearance::icon_button(
                    appearance::Icon::Back,
                    appearance::MUTED,
                    copy.friends,
                    self.removal.is_none().then_some(Message::BackToFriends),
                )),
                text(name)
                    .size(20)
                    .width(Length::Fill)
                    .wrapping(text::Wrapping::WordOrGlyph),
                appearance::icon_button(
                    appearance::Icon::Phone,
                    appearance::ONLINE,
                    call_label,
                    (self.removal.is_none() && online.contains(&conversation.contact))
                        .then_some(Message::Call(conversation.contact)),
                ),
                appearance::icon_button(
                    appearance::Icon::More,
                    appearance::MUTED,
                    tr!(more),
                    (!self.managing && self.removal.is_none())
                        .then_some(Message::ToggleConversationActions),
                ),
            ]
            .spacing(6)
            .align_y(iced::Alignment::Center)
        ]
        .spacing(10);
        if conversation.actions_open {
            page = page.push(
                container(
                    row![
                        button(copy.remove_friend)
                            .style(appearance::quiet)
                            .on_press_maybe((!self.managing).then_some(Message::ConfirmRemoval {
                                contact: conversation.contact,
                                block: false,
                            })),
                        button(copy.block).style(appearance::danger).on_press_maybe(
                            (!self.managing).then_some(Message::ConfirmRemoval {
                                contact: conversation.contact,
                                block: true,
                            })
                        ),
                    ]
                    .spacing(6)
                    .wrap(),
                )
                .align_right(Length::Fill),
            );
        }
        if let Some(removal) = self.removal {
            let (title, hint, action) = if removal.block {
                (copy.block_title, copy.block_hint, copy.block)
            } else {
                (copy.remove_title, copy.remove_hint, copy.remove_friend)
            };
            return page
                .push(
                    container(
                        column![
                            text(title).size(20),
                            text(name),
                            text(hint),
                            text(copy.preservation_hint),
                            row![
                                space::horizontal(),
                                button(copy.cancel)
                                    .style(appearance::quiet)
                                    .on_press(Message::CancelRemoval),
                                button(action)
                                    .style(appearance::danger)
                                    .on_press(Message::ApplyRemoval),
                            ]
                            .spacing(6),
                        ]
                        .spacing(10),
                    )
                    .padding(14)
                    .style(|theme| appearance::card(theme, 8.0)),
                )
                .into();
        }
        if conversation.read_failed {
            page = page.push(
                button(copy.retry)
                    .style(appearance::quiet)
                    .on_press(Message::Reload(conversation.contact)),
            );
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
        for (index, displayed) in conversation.entries[review_start..review_end]
            .iter()
            .enumerate()
        {
            let entry = &displayed.entry;
            let author = if entry.delivery == Delivery::Received {
                name
            } else {
                copy.you
            };
            history = history.push(text(author).size(14)).push(
                displayed
                    .body
                    .view(&entry.message.text, web)
                    .map(Message::Web),
            );
            if entry.delivery == Delivery::Pending {
                history = history.push(
                    row![
                        text(copy.awaiting_delivery).size(14),
                        button(copy.retry).style(appearance::quiet).on_press_maybe(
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
                    button(copy.older)
                        .style(appearance::quiet)
                        .on_press_maybe((review_start > 0).then_some(Message::Older)),
                    button(copy.newer)
                        .style(appearance::quiet)
                        .on_press_maybe((conversation.page > 0).then_some(Message::Newer)),
                ]
                .spacing(8),
            );
        }
        let mut draft = text_editor(&conversation.draft)
            .style(appearance::fields::text_editor)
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
        page.push(
            scrollable(history)
                .style(appearance::fields::scrollable)
                .anchor_bottom()
                .height(Length::Fill),
        )
        .push(draft)
        .push(
            container(
                button(if conversation.sending.is_some() {
                    copy.sending
                } else {
                    copy.send
                })
                .style(appearance::accent)
                .on_press_maybe(ready.then_some(Message::Send)),
            )
            .align_right(Length::Fill),
        )
        .height(Length::Fill)
        .into()
    }
}

fn metadata<'a>(content: impl Into<std::borrow::Cow<'a, str>>) -> iced::widget::Text<'a> {
    text(content.into())
        .size(12)
        .color(appearance::MUTED)
        .wrapping(text::Wrapping::WordOrGlyph)
}

fn status_dot<'a>(color: Color) -> Element<'a, Message> {
    container(space().width(7).height(7))
        .style(move |_| container::background(color).border(iced::border::rounded(4)))
        .into()
}

fn empty_list(label: &'static str) -> Element<'static, Message> {
    container(text(label).size(14).color(appearance::MUTED))
        .padding(22)
        .center_x(Length::Fill)
        .style(|theme| appearance::card(theme, 12.0))
        .into()
}

fn visible_friends<'a>(
    friends: &'a [Friend],
    online: &HashSet<ContactId>,
    preferences: &library::Preferences,
    search: &str,
) -> Vec<&'a Friend> {
    let search = search.trim().to_lowercase();
    let mut visible: Vec<_> = friends
        .iter()
        .filter(|friend| {
            friend.name.to_lowercase().contains(&search)
                && match preferences.friend_filter {
                    FriendFilter::All => true,
                    FriendFilter::Online => online.contains(&friend.id),
                    FriendFilter::Favorites => preferences.favorite_friends.contains(&friend.id),
                }
        })
        .collect();
    visible.sort_by_cached_key(|friend| {
        (
            !online.contains(&friend.id),
            !preferences.favorite_friends.contains(&friend.id),
            friend.name.to_lowercase(),
            friend.id,
        )
    });
    visible
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct ContactWorkspace {
        requests: Vec<Request>,
    }

    impl Workspace for ContactWorkspace {
        fn try_contact_request(
            &mut self,
            request: Request,
        ) -> Result<(), campfire_application::session::QueueUnavailable> {
            self.requests.push(request);
            Ok(())
        }

        fn poll_contact_event(&mut self) -> Option<Event> {
            None
        }
    }

    #[test]
    fn returning_to_friends_preserves_draft_and_marks_hidden_messages_unread() {
        let contact = [7; 32];
        let mut workspace = ContactWorkspace::default();
        let mut panel = Panel::default();
        panel.apply(Event::Friends(vec![Friend {
            id: contact,
            room_peer: "peer".into(),
            name: "Friend".into(),
            avatar: None,
        }]));
        let _ = panel.update(&mut workspace, Message::Open);
        let _ = panel.update(&mut workspace, Message::Select(contact));
        panel.apply(Event::History {
            contact,
            entries: Ok(Vec::new()),
        });
        let conversation = panel.conversation.as_mut().expect("selected conversation");
        conversation.draft = text_editor::Content::with_text("Unsent draft");
        conversation.draft_state = DraftState::Ready;
        assert!(panel.shows_conversation(&contact));

        let _ = panel.update(&mut workspace, Message::BackToFriends);
        assert!(!panel.shows_conversation(&contact));
        panel.apply(Event::Received {
            contact,
            entry: Entry {
                message: campfire_application::contacts::Message {
                    id: "abcdefghijklmnopqrstuv".into(),
                    text: "New message".into(),
                    timestamp: 1,
                },
                delivery: Delivery::Received,
            },
        });
        assert!(panel.unread.contains(&contact));

        let _ = panel.update(&mut workspace, Message::Select(contact));
        assert!(panel.shows_conversation(&contact));
        assert!(!panel.unread.contains(&contact));
        let conversation = panel.conversation.as_ref().expect("preserved conversation");
        assert_eq!(conversation.draft.text(), "Unsent draft");
        assert_eq!(conversation.entries.len(), 1);
        assert_eq!(workspace.requests.len(), 1, "history was loaded only once");
    }
}
