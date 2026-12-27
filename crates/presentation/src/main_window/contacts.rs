//! Friend list and private text conversations in the main window.

use super::{appearance, context_menu, participant_voice};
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
    Alignment, Color, Element, Font, Length, Point, Task, font,
    keyboard::{Key, key::Named},
    mouse,
    widget::{
        Id, button, column, container, responsive, row, rule, scrollable, space, text, text_editor,
        text_input, tooltip,
    },
};
use std::collections::{HashMap, HashSet};

mod directory;
mod history;
use directory::FriendDirectory;
const MESSAGES_PER_PAGE: usize = 80;
const HISTORY_ID: &str = "direct-message-history";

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
    PrivateCall(ContactId),
    Profile(String),
    Voice(participant_voice::Message),
    FriendMenu(ContactId, Point),
    DismissFriendMenu,
    Scrolled(scrollable::Viewport),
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
    pub voice: &'a participant_voice::Panel,
    pub voice_copy: participant_voice::ParticipantVoiceCopy,
}

#[derive(Default)]
pub(super) struct Panel {
    open: bool,
    friends: FriendDirectory,
    search: String,
    avatars: std::collections::HashMap<String, appearance::DisplayAvatar>,
    online: HashSet<ContactId>,
    presence: HashMap<ContactId, ProfilePresence>,
    unread: HashSet<ContactId>,
    conversation: Option<Conversation>,
    drafts: HashMap<ContactId, (String, DraftState)>,
    show_friend_list: bool,
    error: Option<Error>,
    requests: Vec<FriendRequest>,
    blocked: Vec<Friend>,
    managing: bool,
    management_result: Option<Result<(), Error>>,
    removal: Option<Removal>,
    view_visible: bool,
    friend_menu: Option<(ContactId, Point)>,
    voice_gains: std::collections::BTreeMap<String, u16>,
}

#[derive(Clone, Copy)]
struct Removal {
    contact: ContactId,
    block: bool,
}

struct Conversation {
    contact: ContactId,
    entries: Vec<Entry>,
    loading: bool,
    read_failed: bool,
    sending: Option<SendKind>,
    draft: text_editor::Content,
    draft_state: DraftState,
    page: history::Page,
    actions_open: bool,
    at_bottom: bool,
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
            page: history::Page::default(),
            actions_open: false,
            at_bottom: true,
        }
    }

    fn busy(&self) -> bool {
        self.loading || self.sending.is_some()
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
    fn select_conversation(&mut self, contact: ContactId) {
        if let Some(current) = &mut self.conversation
            && current.contact == contact
        {
            // Retry in place. Keep live messages and avoid copying a large draft
            // into the inactive contacts map and back into a new editor.
            current.loading = true;
            current.read_failed = false;
            current.actions_open = false;
            return;
        }
        if let Some(previous) = self.conversation.take()
            && previous.draft_state != DraftState::Empty
        {
            self.drafts.insert(
                previous.contact,
                (previous.draft.text(), previous.draft_state),
            );
        }
        let mut next = Conversation::new(contact);
        if let Some((text, state)) = self.drafts.remove(&contact) {
            next.draft = text_editor::Content::with_text(&text);
            next.draft_state = state;
        }
        self.conversation = Some(next);
    }

    pub(super) fn friend_by_peer(&self, peer: &str) -> Option<&Friend> {
        self.friends.by_peer(peer)
    }

    pub(super) fn voice_gain(&self, peer: &str) -> u16 {
        self.voice_gains.get(peer).copied().unwrap_or(100)
    }

    pub(super) fn update_voice_gain(&mut self, gain: &campfire_application::voice::PeerGain) {
        self.voice_gains.insert(gain.peer.clone(), gain.percent);
    }

    /// Visibility comes from the main window, not merely the selected page.
    pub(super) fn set_view_visible(&mut self, visible: bool) {
        self.view_visible = visible;
        self.mark_visible_read();
    }

    fn mark_visible_read(&mut self) {
        if let Some(contact) = self
            .conversation
            .as_ref()
            .map(|conversation| conversation.contact)
            && self.shows_conversation(&contact)
        {
            self.unread.remove(&contact);
        }
    }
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
        self.friend_menu = None;
        if let Some(conversation) = &mut self.conversation {
            conversation.hide();
        }
    }

    pub(super) fn is_open(&self) -> bool {
        self.open
    }

    pub(super) fn shows_conversation(&self, contact: &ContactId) -> bool {
        self.open
            && self.view_visible
            && self.removal.is_none()
            && self.friend_menu.is_none()
            && !self.show_friend_list
            && self.conversation.as_ref().is_some_and(|conversation| {
                &conversation.contact == contact
                    && conversation.latest()
                    && conversation.at_bottom
                    && !conversation.loading
                    && !conversation.read_failed
            })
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
        let mut task = Task::none();
        if matches!(
            message,
            Message::Select(_) | Message::Reload(_) | Message::BackToFriends
        ) {
            self.friend_menu = None;
        }
        match message {
            Message::Open => {
                self.open = true;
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
                    conversation.hide();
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
            Message::FriendMenu(contact, point) => self.friend_menu = Some((contact, point)),
            Message::DismissFriendMenu => self.friend_menu = None,
            Message::Scrolled(viewport) => {
                if let Some(conversation) = &mut self.conversation {
                    // This scrollable is bottom-anchored: absolute y=0 is the latest message.
                    conversation.at_bottom = viewport.absolute_offset().y <= 1.0;
                }
            }
            Message::Web(_)
            | Message::OpenRoom(_)
            | Message::Call(_)
            | Message::PrivateCall(_)
            | Message::Profile(_)
            | Message::Voice(_)
            | Message::MissedCalls
            | Message::Library(_) => {}
            Message::Select(contact)
                if self.removal.is_none()
                    && self.conversation.as_ref().is_some_and(|current| {
                        current.contact == contact && !current.read_failed
                    }) =>
            {
                self.show_friend_list = false;
            }
            Message::Select(contact) | Message::Reload(contact) => {
                let can_open = self.removal.is_none()
                    && self.friends.get(&contact).is_some()
                    && self.conversation.as_ref().is_none_or(|current| {
                        !current.busy() && (current.contact != contact || current.read_failed)
                    });
                if can_open {
                    match workspace.try_contact_request(Request::ReadHistory(contact)) {
                        Ok(()) => {
                            self.error = None;
                            self.select_conversation(contact);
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
                        conversation.older();
                        None
                    }
                    Message::Newer => {
                        conversation.newer();
                        if conversation.latest() {
                            conversation.at_bottom = true;
                            task = iced::widget::operation::snap_to(
                                Id::new(HISTORY_ID),
                                iced::widget::operation::RelativeOffset::START,
                            );
                        }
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
        self.mark_visible_read();
        task
    }

    pub(super) fn apply(&mut self, event: Event) {
        match event {
            Event::VoiceGains(gains) => self.voice_gains = gains,
            Event::VoiceGain(Ok(gain)) => self.update_voice_gain(&gain),
            Event::VoiceGain(Err(_)) => {}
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
                let friends = FriendDirectory::new(friends);
                let has_friend = |contact| friends.get(&contact).is_some();
                if self
                    .friend_menu
                    .is_some_and(|(contact, _)| !has_friend(contact))
                {
                    self.friend_menu = None;
                }
                self.online.retain(|contact| has_friend(*contact));
                self.presence.retain(|contact, _| has_friend(*contact));
                self.unread.retain(|contact| has_friend(*contact));
                self.drafts.retain(|contact, _| has_friend(*contact));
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
                            conversation.receive_history(entries);
                        }
                        Err(error) => {
                            conversation.read_failed = true;
                            self.error = Some(error);
                        }
                    }
                }
            }
            Event::Received { contact, entry } => {
                let visible = self.shows_conversation(&contact);
                if let Some(conversation) = self
                    .conversation
                    .as_mut()
                    .filter(|conversation| conversation.contact == contact)
                {
                    conversation.apply_entry(entry);
                    if !visible {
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
                                conversation.show_latest();
                            }
                        }
                        Err(error) => self.error = Some(error),
                    }
                }
            }
        }
        self.mark_visible_read();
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
        let show_conversation = self.conversation.is_some() && !self.show_friend_list;
        let split = show_conversation && width >= 760.0;
        let padding = if width >= 600.0 { 24 } else { 12 };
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
        let body: Element<'_, Message> = if split {
            row![
                self.friend_list(copy, call_label, library, width, true),
                container(self.conversation_view(copy, web, call_label, library.members, false))
                    .padding(16)
                    .style(|theme| appearance::card(theme, 12.0))
                    .width(Length::Fill)
                    .height(Length::Fill),
            ]
            .spacing(16)
            .height(Length::Fill)
            .into()
        } else if show_conversation {
            self.conversation_view(copy, web, call_label, library.members, true)
        } else {
            self.friend_list(copy, call_label, library, width, false)
        };
        let mut page = column![header, body]
            .spacing(14)
            .width(Length::Fill)
            .height(Length::Fill);
        if let Some(error) = self.error {
            page = page.push(text(match error {
                Error::Queue(_) => copy.queue_unavailable,
                Error::ReadHistory => copy.history_failed,
                Error::InvalidMessage | Error::Send => copy.send_failed,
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

    fn friend_list<'a>(
        &'a self,
        copy: ContactsCopy,
        call_label: &'static str,
        library: LibraryView<'a>,
        width: f32,
        split: bool,
    ) -> Element<'a, Message> {
        let enabled = self.removal.is_none()
            && self
                .conversation
                .as_ref()
                .is_none_or(|conversation| !conversation.busy());
        let list_width = (width * 0.34).clamp(244.0, 360.0);
        let show_call_label = !split && width >= 470.0;
        let mut friends = column![].spacing(8).width(Length::Fill);
        if !self.requests.is_empty() {
            friends = friends.push(self.requests_view(copy));
        }
        let mut visible = self
            .visible_friends(library.members, library.preferences)
            .peekable();
        if self.friends.is_empty() {
            if self.requests.is_empty() {
                friends = friends.push(empty_list(copy.no_friends));
            }
        } else if visible.peek().is_none() {
            friends = friends.push(empty_list(library.copy.no_friends_found));
        }
        for (friend, presence) in visible {
            let online = presence.is_some();
            let favorite = library.preferences.favorite_friends.contains(&friend.id);
            let selected = split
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
            let friend_row = container(
                row![
                    conversation,
                    tooltip(
                        button(
                            container(text(if favorite { "★" } else { "☆" }).size(18)).center(32)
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
            .style(|theme| appearance::card(theme, 12.0));
            friends = friends.push(context_menu::trigger(
                friend_row.into(),
                mouse::Button::Right,
                move |point| Message::FriendMenu(friend.id, point),
            ));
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
        list.into()
    }

    pub(super) fn context_menu<'a>(
        &'a self,
        copy: ContactsCopy,
        call_label: &'static str,
        library: LibraryView<'a>,
    ) -> Option<(Element<'a, Message>, Point)> {
        let (contact, point) = self.friend_menu?;
        let friend = self.friends.get(&contact)?;
        let available = self.friend_available(friend, library.members);
        let action = |icon, label, message| {
            button(
                row![
                    appearance::icon(icon, 16.0, appearance::MUTED),
                    text(label).size(13)
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            )
            .style(appearance::link)
            .width(Length::Fill)
            .padding([6, 8])
            .on_press_maybe(message)
        };
        let body = column![
            text(&friend.name).size(14),
            rule::horizontal(1).style(appearance::rule_style),
            action(
                appearance::Icon::Friends,
                tr!(profile),
                Some(Message::Profile(friend.room_peer.clone()))
            ),
            action(
                appearance::Icon::Chat,
                copy.direct_messages,
                Some(Message::Select(contact))
            ),
            action(
                appearance::Icon::Phone,
                call_label,
                available.then_some(Message::Call(contact))
            ),
            action(
                appearance::Icon::Phone,
                tr!(private_call),
                self.online
                    .contains(&contact)
                    .then_some(Message::PrivateCall(contact))
            ),
            rule::horizontal(1).style(appearance::rule_style),
            text(library.voice_copy.gain)
                .size(12)
                .color(appearance::MUTED),
            library
                .voice
                .controls_for(
                    &friend.room_peer,
                    self.voice_gain(&friend.room_peer),
                    library.voice_copy,
                    true
                )
                .map(Message::Voice),
        ]
        .spacing(4);
        Some((
            container(body)
                .padding(10)
                .width(280)
                .style(appearance::dialog)
                .into(),
            point,
        ))
    }

    pub(super) fn escape_action(&self) -> Message {
        if self.friend_menu.is_some() {
            Message::DismissFriendMenu
        } else {
            Message::Close
        }
    }

    pub(super) fn dismiss_menu(&mut self) {
        self.friend_menu = None;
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
        members: &[campfire_application::contacts::RoomParticipant],
        show_back: bool,
    ) -> Element<'a, Message> {
        let Some(conversation) = &self.conversation else {
            return container(text(copy.choose_friend))
                .center(Length::Fill)
                .into();
        };
        let friend = self.friends.get(&conversation.contact);
        let name = friend.map_or(copy.direct_messages, |friend| friend.name.as_str());
        let available = friend.is_some_and(|friend| self.friend_available(friend, members));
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
                    (self.removal.is_none() && available)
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
        let review_start = conversation.range().start;
        let mut history = column![].spacing(10).padding([0, 10]);
        if conversation.loading {
            history = history.push(text(copy.loading));
        } else if conversation.entries.is_empty() && !conversation.read_failed {
            history = history.push(text(copy.no_messages));
        }
        for (index, (entry, displayed)) in conversation.visible_entries().enumerate() {
            let author = if entry.delivery == Delivery::Received {
                name
            } else {
                copy.you
            };
            history = history
                .push(
                    row![text(author).size(14)]
                        .extend(
                            displayed
                                .time
                                .as_deref()
                                .map(|time| text(time).size(11).color(appearance::MUTED).into()),
                        )
                        .spacing(8)
                        .align_y(Alignment::Center),
                )
                .push(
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
        conversation.form(copy, page, history)
    }
}

impl Conversation {
    fn form<'a>(
        &'a self,
        copy: ContactsCopy,
        mut heading: iced::widget::Column<'a, Message>,
        history: iced::widget::Column<'a, Message>,
    ) -> Element<'a, Message> {
        let has_older = self.range().start > 0;
        if has_older || !self.latest() {
            heading = heading.push(
                row![
                    button(copy.older)
                        .style(appearance::quiet)
                        .on_press_maybe(has_older.then_some(Message::Older)),
                    button(copy.newer)
                        .style(appearance::quiet)
                        .on_press_maybe((!self.latest()).then_some(Message::Newer)),
                ]
                .spacing(8),
            );
        }
        let mut draft = text_editor(&self.draft)
            .style(appearance::fields::text_editor)
            .placeholder(copy.draft)
            .height(88)
            .key_binding(direct_key_binding);
        if !self.busy() {
            draft = draft.on_action(Message::Edit);
        }
        if self.draft_state == DraftState::TooLong {
            heading = heading.push(text(copy.message_too_long));
        }
        let ready = !self.busy() && self.draft_state == DraftState::Ready;
        // Keep the scrollable and editor in the same widget slots when the
        // first new message adds navigation to a partially filled page.
        column![
            heading,
            scrollable(history)
                .id(Id::new(HISTORY_ID))
                .style(appearance::fields::scrollable)
                .anchor_bottom()
                .on_scroll(Message::Scrolled)
                .height(Length::Fill),
            draft,
            container(
                button(if self.sending.is_some() {
                    copy.sending
                } else {
                    copy.send
                })
                .style(appearance::accent)
                .on_press_maybe(ready.then_some(Message::Send)),
            )
            .align_right(Length::Fill)
        ]
        .spacing(10)
        .height(Length::Fill)
        .into()
    }
}

fn direct_key_binding(press: text_editor::KeyPress) -> Option<text_editor::Binding<Message>> {
    if !matches!(press.status, text_editor::Status::Focused { .. }) {
        return None;
    }
    if press.key == Key::Named(Named::Enter) && press.modifiers.command() {
        return Some(text_editor::Binding::Custom(Message::Send));
    }
    text_editor::Binding::from_key_press(press)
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
        panel.set_view_visible(true);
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

    #[test]
    fn unsent_direct_text_follows_the_friend_until_they_are_removed() {
        let first = [1; 32];
        let second = [2; 32];
        let mut panel = Panel::default();
        panel.select_conversation(first);
        let conversation = panel.conversation.as_mut().unwrap();
        conversation.draft = text_editor::Content::with_text("first draft");
        conversation.draft_state = DraftState::Ready;
        panel.select_conversation(second);
        assert!(panel.conversation.as_ref().unwrap().draft.text().is_empty());
        panel.select_conversation(first);
        let restored = panel.conversation.as_ref().unwrap();
        assert_eq!(restored.draft.text(), "first draft");
        assert!(restored.draft_state == DraftState::Ready);
        panel.select_conversation(second);
        panel.apply(Event::Friends(Vec::new()));
        assert!(panel.drafts.is_empty());
        assert!(panel.conversation.is_none());
    }

    #[test]
    fn a_failed_history_read_keeps_unread_until_a_visible_retry_succeeds() {
        let contact = [9; 32];
        let mut workspace = ContactWorkspace::default();
        let mut panel = Panel::default();
        panel.apply(Event::Friends(vec![Friend {
            id: contact,
            room_peer: "peer".into(),
            name: "Friend".into(),
            avatar: None,
        }]));
        panel.unread.insert(contact);
        panel.set_view_visible(true);
        let _ = panel.update(&mut workspace, Message::Open);
        let _ = panel.update(&mut workspace, Message::Select(contact));
        panel.apply(Event::History {
            contact,
            entries: Err(Error::ReadHistory),
        });
        assert!(panel.unread.contains(&contact));
        assert!(!panel.shows_conversation(&contact));

        let entry = Entry {
            message: campfire_application::contacts::Message {
                id: "abcdefghijklmnopqrstuv".into(),
                text: "Arrived while retrying".into(),
                timestamp: 1,
            },
            delivery: Delivery::Received,
        };
        panel.apply(Event::Received {
            contact,
            entry: entry.clone(),
        });
        let draft = "x".repeat(MAX_TEXT_BYTES + 1);
        let _ = panel.update(
            &mut workspace,
            Message::Edit(text_editor::Action::Edit(text_editor::Edit::Paste(
                draft.clone().into(),
            ))),
        );
        let _ = panel.update(&mut workspace, Message::Reload(contact));
        assert_eq!(panel.conversation.as_ref().unwrap().entries.len(), 1);
        panel.set_view_visible(false);
        panel.apply(Event::History {
            contact,
            entries: Ok(vec![entry]),
        });
        let current = panel.conversation.as_ref().unwrap();
        assert_eq!(current.entries.len(), 1);
        assert_eq!(current.draft.text(), draft);
        assert!(current.draft_state == DraftState::TooLong);
        assert!(panel.unread.contains(&contact));
        panel.set_view_visible(true);
        assert!(!panel.unread.contains(&contact));
    }

    #[test]
    fn hidden_or_scrolled_direct_conversation_keeps_unread_until_it_is_really_visible() {
        let contact = [8; 32];
        let mut panel = Panel {
            open: true,
            ..Default::default()
        };
        let mut conversation = Conversation::new(contact);
        conversation.loading = false;
        panel.conversation = Some(conversation);
        let incoming = |number: usize| Event::Received {
            contact,
            entry: Entry {
                message: campfire_application::contacts::Message {
                    id: format!("{number:022}"),
                    text: "Unread".into(),
                    timestamp: 1,
                },
                delivery: Delivery::Received,
            },
        };
        let mut call = crate::main_window::call_panel::Panel::default();
        call.grid.update(crate::calls::Message::ToggleFullscreen);
        panel.set_view_visible(!call.covers_contacts());
        panel.apply(incoming(1));
        assert!(!panel.shows_conversation(&contact));
        call.grid.update(crate::calls::Message::ExitFullscreen);
        assert!(!call.covers_contacts());
        call.missed_open = true;
        assert!(call.dialog_or_menu_open() && call.covers_contacts());
        call.missed_open = false;
        assert!(!call.dialog_or_menu_open());
        assert!(
            panel.unread.contains(&contact),
            "a conversation behind the fullscreen call cannot read a DM"
        );
        panel.conversation.as_mut().unwrap().at_bottom = false;
        panel.set_view_visible(true);
        assert!(
            panel.unread.contains(&contact),
            "reading older lines must not clear new DM"
        );
        assert!(
            !panel.shows_conversation(&contact),
            "new-message notification remains available"
        );
        panel.conversation.as_mut().unwrap().at_bottom = true;
        panel.friend_menu = Some((contact, Point::ORIGIN));
        panel.set_view_visible(true);
        assert!(panel.unread.contains(&contact));
        panel.friend_menu = None;
        panel.set_view_visible(true);
        assert!(!panel.unread.contains(&contact));
        assert!(panel.shows_conversation(&contact));
        assert_eq!(panel.conversation.as_ref().unwrap().entries.len(), 1);

        panel.conversation.as_mut().unwrap().at_bottom = false;
        panel.apply(incoming(2));
        panel.set_view_visible(false);
        panel.set_view_visible(true);
        assert!(panel.unread.contains(&contact));
        assert_eq!(panel.conversation.as_ref().unwrap().range(), 0..1);
        let _ = panel.update(&mut ContactWorkspace::default(), Message::Newer);
        assert!(panel.shows_conversation(&contact));
        assert!(!panel.unread.contains(&contact));
        panel.apply(incoming(3));
        assert_eq!(panel.conversation.as_ref().unwrap().range(), 0..3);
    }

    #[test]
    fn direct_send_shortcut_requires_the_editor_focus() {
        use iced::keyboard::{
            Modifiers,
            key::{Code, Physical},
        };
        let press = |status| text_editor::KeyPress {
            key: Key::Named(Named::Enter),
            modified_key: Key::Named(Named::Enter),
            physical_key: Physical::Code(Code::Enter),
            modifiers: Modifiers::CTRL,
            text: None,
            status,
        };
        for status in [
            text_editor::Status::Active,
            text_editor::Status::Hovered,
            text_editor::Status::Disabled,
        ] {
            assert!(direct_key_binding(press(status)).is_none());
        }
        assert!(matches!(
            direct_key_binding(press(text_editor::Status::Focused { is_hovered: false })),
            Some(text_editor::Binding::Custom(Message::Send))
        ));
    }
}
