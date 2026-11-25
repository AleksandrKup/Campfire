use crate::{VoiceCopy, WindowActivation, WindowActivationEvent};
use campfire_application::{
    build_information::ReportExporter,
    chat::history_search::{HistorySearch, Scope, SearchRoom},
    chat::room_files::Destination as FileDestination,
    contacts::{RoomParticipant, Workspace as ContactWorkspace},
    history::retention::{Event as RetentionEvent, Workspace as RetentionWorkspace},
    network_settings::Workspace as NetworkWorkspace,
    notifications::{self, Workspace as NotificationWorkspace},
    profile::{
        Avatar, Language, Workspace as ProfileWorkspace,
        avatar_settings::Workspace as AvatarWorkspace, backup::Workspace as BackupWorkspace,
    },
    room::{
        RoomError, RoomEvent, RoomInfo, RoomMessage, RoomRequest, RoomWorkspace, TextChannel,
        VoiceRequest, VoiceState,
    },
    session::QueueUnavailable,
    voice::settings::Workspace as VoiceWorkspace,
};
use iced::{
    Color, Element, Length, Subscription, Task, clipboard, time,
    widget::{Id, button, column, container, image, opaque, row, stack, text},
    window,
};
use std::{
    cell::RefCell,
    collections::{HashMap, VecDeque},
    sync::Arc,
    time::{Duration, Instant},
};

mod appearance;
mod chat;
mod chat_actions;
mod contacts;
mod history_search;
mod navigation;
mod reactions;
mod room_drafts;
mod room_entry;
mod room_files;
mod settings;
pub use chat_actions::ChatActionsCopy;
pub use contacts::ContactsCopy;
pub use history_search::HistorySearchCopy;
pub use reactions::ReactionCopy;
pub use room_entry::RoomEntryCopy;
pub use room_files::RoomFilesCopy;
pub use settings::{
    AvatarCopy, BackupCopy, InterfaceCopy, NetworkCopy, NotificationCopy, RetentionCopy,
    SettingsCopy, SettingsSetup, StatusCopy, StorageCopy, VoiceSettingsCopy,
};

const MAX_VISIBLE_MESSAGES: usize = 240;
const MAX_EVENTS_PER_TICK: usize = 24;
const DEFAULT_WINDOW_WIDTH: f32 = 1380.0;

pub struct SavedRoom {
    pub id: String,
    pub title: String,
}

#[derive(Clone, Copy)]
pub struct MainWindowCopy {
    pub rooms: &'static str,
    pub room_entry: RoomEntryCopy,
    pub leave: &'static str,
    pub cancel: &'static str,
    pub copy_invite: &'static str,
    pub invite_copied: &'static str,
    pub room_menu: &'static str,
    pub channel_list: &'static str,
    pub settings_menu: &'static str,
    pub choose_room: &'static str,
    pub opening: &'static str,
    pub members: fn(usize) -> String,
    pub no_messages: &'static str,
    pub send: &'static str,
    pub composer_placeholder: fn(&str) -> String,
    pub participants_toggle: &'static str,
    pub online: &'static str,
    pub voice_join: &'static str,
    pub dismiss_notice: &'static str,
    pub room_attachments_short: &'static str,
    pub room_pins_short: &'static str,
    pub message_deleted: &'static str,
    pub channels: [&'static str; 3],
    pub voice: VoiceCopy,
    pub settings: SettingsCopy,
    pub chat_actions: ChatActionsCopy,
    pub reactions: ReactionCopy,
    pub files: RoomFilesCopy,
    pub contacts: ContactsCopy,
    pub history_search: HistorySearchCopy,
    pub room_error: fn(&RoomError) -> String,
}

pub struct MainWindowSetup {
    pub saved: Vec<SavedRoom>,
    pub notice: Option<String>,
    pub settings: SettingsSetup,
    pub local_avatar: Option<Avatar>,
    pub participants_visible: bool,
    pub notification_publisher: Arc<dyn notifications::Publisher>,
    pub copy_for_language: fn(Language) -> MainWindowCopy,
    pub history_search: Box<dyn HistorySearch>,
}

pub fn run_main_window<
    Workspace: RoomWorkspace
        + ProfileWorkspace
        + VoiceWorkspace
        + ContactWorkspace
        + AvatarWorkspace
        + BackupWorkspace
        + NetworkWorkspace
        + NotificationWorkspace
        + RetentionWorkspace
        + 'static,
>(
    workspace: Workspace,
    report_exporter: impl ReportExporter + 'static,
    setup: MainWindowSetup,
    activation: WindowActivation,
    icon: &[u8; 64 * 64 * 4],
) -> iced::Result {
    let window_icon = window::icon::from_rgba(icon.to_vec(), 64, 64).ok();
    let time_zone = jiff::tz::TimeZone::system();
    // Application::run initializes this single native window once.
    let initial = RefCell::new(Some((workspace, report_exporter, setup)));
    iced::application(
        move || {
            let (workspace, report_exporter, setup) = initial
                .borrow_mut()
                .take()
                .expect("Iced initializes the desktop window once");
            let copy = (setup.copy_for_language)(setup.settings.identity.language);
            MainWindow {
                workspace,
                copy,
                copy_for_language: setup.copy_for_language,
                activation: activation.clone(),
                room: None,
                messages: VecDeque::new(),
                members: Vec::new(),
                member_avatars: HashMap::new(),
                account_avatar: setup.local_avatar.map(avatar_image),
                time_zone: time_zone.clone(),
                saved: setup.saved,
                drafts: room_drafts::Drafts::default(),
                chat_actions: chat_actions::State::default(),
                reactions: reactions::Controls::default(),
                files: room_files::State::default(),
                contacts: contacts::Panel::default(),
                history_search: history_search::Panel::new(setup.history_search),
                room_entry: room_entry::Dialog::default(),
                status: setup.notice,
                transition: None,
                sending: false,
                voice: VoiceState::default(),
                voice_pending: false,
                menu: None,
                participants_visible: setup.participants_visible,
                window_width: DEFAULT_WINDOW_WIDTH,
                focused: true,
                notification_policy: notifications::Policy::default(),
                notification_publisher: setup.notification_publisher,
                window: None,
                close_request: None,
                settings: settings::Panels::new(setup.settings, report_exporter, copy.settings),
            }
        },
        update,
        view,
    )
    .title("Campfire")
    .window(window::Settings {
        size: iced::Size::new(DEFAULT_WINDOW_WIDTH, 900.0),
        min_size: Some(iced::Size::new(1000.0, 650.0)),
        icon: window_icon,
        exit_on_close_request: false,
        ..window::Settings::default()
    })
    .theme(|state: &MainWindow<Workspace, _>| state.settings.theme().clone())
    .scale_factor(|state| state.settings.interface_preferences().scale.factor())
    .subscription(subscriptions)
    .run()
}

struct MainWindow<Workspace, Exporter> {
    workspace: Workspace,
    copy: MainWindowCopy,
    copy_for_language: fn(Language) -> MainWindowCopy,
    activation: WindowActivation,
    room: Option<RoomInfo>,
    messages: VecDeque<RoomMessage>,
    members: Vec<RoomParticipant>,
    member_avatars: HashMap<String, image::Handle>,
    account_avatar: Option<image::Handle>,
    time_zone: jiff::tz::TimeZone,
    saved: Vec<SavedRoom>,
    drafts: room_drafts::Drafts,
    chat_actions: chat_actions::State,
    reactions: reactions::Controls,
    files: room_files::State,
    contacts: contacts::Panel,
    history_search: history_search::Panel,
    room_entry: room_entry::Dialog,
    status: Option<String>,
    transition: Option<RoomTransition>,
    sending: bool,
    voice: VoiceState,
    voice_pending: bool,
    menu: Option<navigation::Menu>,
    participants_visible: bool,
    window_width: f32,
    focused: bool,
    notification_policy: notifications::Policy,
    notification_publisher: Arc<dyn notifications::Publisher>,
    window: Option<window::Id>,
    close_request: Option<window::Id>,
    settings: settings::Panels<Exporter>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RoomTransition {
    Opening,
    Leaving,
}

impl<Workspace: RoomWorkspace, Exporter> MainWindow<Workspace, Exporter> {
    fn close_when_idle(&mut self) -> Task<Message> {
        if !self.settings.is_writing()
            && !self.sending
            && !self.chat_actions.is_busy()
            && !self.reactions.is_busy()
            && !self.files.is_sending()
            && let Some(id) = self.close_request
            && self.drafts.flush(&mut self.workspace, true) != Err(QueueUnavailable::Full)
        {
            self.close_request = None;
            return window::close(id);
        }
        Task::none()
    }

    fn can_change_room(&self) -> bool {
        self.transition.is_none()
            && !self.sending
            && !self.voice_pending
            && !self.chat_actions.is_busy()
            && !self.reactions.is_busy()
            && !self.files.is_sending()
    }

    fn room_input_available(&self) -> bool {
        !self.room_entry.is_open()
            && self.panels_are_closed()
            && !self.chat_actions.dialog_open()
            && !self.files.dialog_open()
    }

    fn panels_are_closed(&self) -> bool {
        !self.settings.is_open() && !self.contacts.is_open() && !self.history_search.is_open()
    }

    fn open(&mut self, request: RoomRequest) {
        let result = self
            .drafts
            .flush(&mut self.workspace, true)
            .map_err(RoomError::Queue)
            .and_then(|()| self.workspace.open(request));
        match result {
            Ok(()) => {
                self.transition = Some(RoomTransition::Opening);
                self.status = Some(self.copy.opening.into());
            }
            Err(error) => self.show_open_error(error),
        }
    }

    fn show_open_error(&mut self, error: RoomError) {
        let message = (self.copy.room_error)(&error);
        if self.room_entry.is_open() {
            self.status = None;
            self.room_entry.show_error(message);
        } else {
            self.status = Some(message);
        }
    }

    fn leave(&mut self) {
        let result = self
            .drafts
            .flush(&mut self.workspace, true)
            .map_err(RoomError::Queue)
            .and_then(|()| self.workspace.leave());
        match result {
            Ok(()) => {
                self.transition = Some(RoomTransition::Leaving);
                self.room_entry.dismiss();
            }
            Err(error) => self.show_open_error(error),
        }
    }

    fn apply_room_event(&mut self, event: RoomEvent) -> Option<notifications::Delivery> {
        if self.transition == Some(RoomTransition::Leaving)
            && !matches!(
                event,
                RoomEvent::Left
                    | RoomEvent::NetworkSettings(_)
                    | RoomEvent::NotificationsChanged(_)
                    | RoomEvent::HistoryRetention(_)
                    | RoomEvent::Attention(_)
            )
        {
            return None;
        }
        match event {
            RoomEvent::Opened {
                room,
                history,
                drafts,
            } => {
                if let Some(saved) = self.saved.iter_mut().find(|saved| saved.id == room.id) {
                    saved.title.clone_from(&room.title);
                } else {
                    self.saved.push(SavedRoom {
                        id: room.id.clone(),
                        title: room.title.clone(),
                    });
                }
                let count = history.len().saturating_sub(MAX_VISIBLE_MESSAGES);
                self.messages = history.into_iter().skip(count).collect();
                self.drafts.restore(room.id.clone(), drafts);
                self.chat_actions = chat_actions::State::new(room.can_manage_shared_pins);
                self.reactions = reactions::Controls::default();
                self.files.set_destination(Some(FileDestination {
                    room_id: room.id.clone(),
                    session_id: room.session_id,
                    channel: self.drafts.channel(),
                }));
                self.members.clear();
                self.member_avatars.clear();
                self.voice = VoiceState::default();
                self.voice_pending = false;
                self.room_entry.dismiss();
                self.room = Some(room);
                self.transition = None;
                self.status = None;
            }
            RoomEvent::Invitation(invitation) => {
                if let Some(room) = &mut self.room {
                    room.invitation = Some(invitation);
                }
            }
            RoomEvent::Members(mut members) => {
                let mut previous = std::mem::take(&mut self.member_avatars);
                let mut images = HashMap::with_capacity(previous.len());
                for member in &mut members {
                    if let Some(avatar) = member.avatar.take() {
                        let image = previous
                            .remove(&member.id)
                            .filter(|image| same_avatar(image, &avatar))
                            .or_else(|| {
                                self.account_avatar
                                    .as_ref()
                                    .filter(|image| same_avatar(image, &avatar))
                                    .cloned()
                            })
                            .unwrap_or_else(|| avatar_image(avatar));
                        images.insert(member.id.clone(), image);
                    }
                }
                self.member_avatars = images;
                self.members = members;
            }
            RoomEvent::Message(message) => {
                self.chat_actions.message_changed(&message);
                if let Some(previous) = self.messages.iter_mut().find(|previous| {
                    previous.author_id == message.author_id && previous.id == message.id
                }) {
                    *previous = message;
                } else {
                    if self.messages.len() == MAX_VISIBLE_MESSAGES {
                        self.messages.pop_front();
                    }
                    self.messages.push_back(message);
                }
            }
            RoomEvent::NetworkSettings(event) => self.settings.apply_network(event),
            RoomEvent::NotificationsChanged(event) => {
                self.settings.apply_notifications(event);
                if matches!(event, notifications::Event::Saved(_)) {
                    return self.notification_policy.dismiss();
                }
            }
            RoomEvent::HistoryRetention(event) => {
                if let RetentionEvent::ArchiveChanged { room_id } = &event {
                    self.history_search.archive_changed(room_id);
                }
                self.settings.apply_retention(event);
            }
            RoomEvent::Attention(attention) => {
                let visible = match attention.origin {
                    notifications::Origin::Room(channel) => {
                        self.room_input_available() && self.drafts.channel() == channel
                    }
                    notifications::Origin::Direct(contact) => {
                        self.contacts.shows_conversation(&contact)
                    }
                    notifications::Origin::Call => true,
                };
                let preferences = self.settings.notification_preferences().desktop;
                if self.focused
                    && attention.origin == notifications::Origin::Call
                    && preferences.enabled
                    && preferences.calls
                    && self.settings.allows_notifications()
                {
                    self.status = Some(
                        (self.copy.settings.notifications.generic)(notifications::Kind::Call)
                            .into(),
                    );
                }
                return self.notification_policy.show(
                    preferences,
                    attention,
                    (self.focused && visible) || !self.settings.allows_notifications(),
                    self.copy.settings.notifications.generic,
                    Instant::now(),
                );
            }
            RoomEvent::Status(status) => self.status = (!status.is_empty()).then_some(status),
            RoomEvent::OpenFailed(error) => {
                self.transition = None;
                self.show_open_error(error);
            }
            RoomEvent::Left => {
                self.clear_room();
                self.transition = None;
                self.status = None;
            }
            RoomEvent::Closed(error) => {
                self.clear_room();
                if self.transition == Some(RoomTransition::Opening) {
                    self.show_open_error(error);
                } else {
                    self.status = Some((self.copy.room_error)(&error));
                }
                self.transition = None;
            }
            RoomEvent::VoiceChanged(voice) => {
                self.voice_pending = false;
                self.voice = voice;
                self.status = None;
            }
            RoomEvent::VoiceFailed { error, state } => {
                self.voice_pending = false;
                self.voice = state;
                self.status = Some((self.copy.room_error)(&error));
            }
            RoomEvent::ChatAction(result) => self.chat_actions.complete(result),
            RoomEvent::SharedPins(pins) => self.chat_actions.shared_pins_changed(pins),
            RoomEvent::Reactions(update) => {
                if let Some(message) = self
                    .messages
                    .iter_mut()
                    .find(|message| update.target.matches(message))
                {
                    message.reactions = update.summary;
                }
                self.reactions.finished(update.local);
            }
            RoomEvent::ReactionFailed { error, local } => self.reactions.failed(error, local),
            RoomEvent::Files(event) => self.files.apply(event),
            RoomEvent::SendAccepted => {
                self.drafts.edit(String::new());
                self.chat_actions.clear_reply();
                self.sending = false;
            }
            RoomEvent::SendFailed(error) => {
                self.sending = false;
                self.status = Some((self.copy.room_error)(&error));
            }
        }
        None
    }

    fn deliver_notification(&self, delivery: Option<notifications::Delivery>) -> Task<Message> {
        delivery.map_or_else(Task::none, |delivery| {
            Task::future(self.notification_publisher.clone().deliver(delivery)).discard()
        })
    }

    fn clear_room(&mut self) {
        self.room = None;
        self.members.clear();
        self.member_avatars.clear();
        self.messages.clear();
        self.chat_actions = chat_actions::State::default();
        self.reactions = reactions::Controls::default();
        self.files.set_destination(None);
        self.sending = false;
        self.voice = VoiceState::default();
        self.voice_pending = false;
    }

    fn can_send(&self) -> bool {
        self.room_input_available()
            && self.room.is_some()
            && self.transition.is_none()
            && !self.sending
            && !self.drafts.text().trim().is_empty()
    }
}

fn avatar_image(avatar: Avatar) -> image::Handle {
    image::Handle::from_rgba(
        avatar.width,
        avatar.height,
        bytes::Bytes::from_owner(avatar.rgba),
    )
}

fn same_avatar(image: &image::Handle, avatar: &Avatar) -> bool {
    matches!(image, image::Handle::Rgba { pixels, .. } if pixels.as_ptr() == avatar.rgba.as_ptr())
}

#[derive(Clone, Debug)]
enum Message {
    RoomEntry(room_entry::Message),
    Settings(settings::Message),
    ChatActions(chat_actions::Message),
    Reactions(reactions::Message),
    Files(room_files::Message),
    Contacts(contacts::Message),
    OpenHistory { all_rooms: bool },
    HistorySearch(history_search::Message),
    OpenSaved(usize),
    Leave,
    Channel(TextChannel),
    Draft(String),
    Send,
    CopyInvitation,
    ToggleMenu(navigation::Menu),
    DismissMenu,
    ToggleParticipants,
    DismissStatus,
    Voice(VoiceRequest),
    Tick,
    WindowResized(iced::Size),
    WindowFocused(bool),
    CloseRequested(window::Id),
    Activation(WindowActivationEvent),
}

impl Message {
    fn dismisses_menu(&self) -> bool {
        !matches!(
            self,
            Self::ToggleMenu(_)
                | Self::Tick
                | Self::WindowResized(_)
                | Self::WindowFocused(_)
                | Self::Activation(_)
        )
    }
}

fn channel_index(channel: TextChannel) -> usize {
    match channel {
        TextChannel::General => 0,
        TextChannel::Games => 1,
        TextChannel::Media => 2,
    }
}

fn subscriptions<Workspace, Exporter>(
    state: &MainWindow<Workspace, Exporter>,
) -> Subscription<Message> {
    let interval = if state.transition.is_some()
        || state.room.is_some()
        || state.settings.is_writing()
        || state.contacts.is_open()
        || state.history_search.is_busy()
    {
        Duration::from_millis(90)
    } else {
        Duration::from_millis(350)
    };
    Subscription::batch([
        settings::zoom_shortcuts().map(Message::Settings),
        state.activation.subscription().map(Message::Activation),
        iced::event::listen_with(|event, _, _| match event {
            iced::Event::Window(window::Event::Focused) => Some(Message::WindowFocused(true)),
            iced::Event::Window(window::Event::Unfocused) => Some(Message::WindowFocused(false)),
            _ => None,
        }),
        window::resize_events().map(|(_, size)| Message::WindowResized(size)),
        window::close_requests().map(Message::CloseRequested),
        room_files::dropped_files().map(Message::Files),
        time::every(interval).map(|_| Message::Tick),
        if state.settings.is_open() {
            settings::shortcuts().map(Message::Settings)
        } else if state.contacts.is_open() {
            contacts::shortcuts().map(Message::Contacts)
        } else if state.history_search.is_open() {
            history_search::shortcuts().map(Message::HistorySearch)
        } else if state.room_entry.is_open() {
            room_entry::shortcuts().map(Message::RoomEntry)
        } else if state.chat_actions.dialog_open() {
            chat_actions::shortcuts().map(Message::ChatActions)
        } else if state.files.dialog_open() {
            room_files::shortcuts().map(Message::Files)
        } else if state.menu.is_some() {
            navigation::shortcuts()
        } else {
            Subscription::none()
        },
    ])
}

fn update<
    Workspace: RoomWorkspace
        + ProfileWorkspace
        + VoiceWorkspace
        + ContactWorkspace
        + AvatarWorkspace
        + BackupWorkspace
        + NetworkWorkspace
        + NotificationWorkspace
        + RetentionWorkspace,
    Exporter: ReportExporter,
>(
    state: &mut MainWindow<Workspace, Exporter>,
    message: Message,
) -> Task<Message> {
    if message.dismisses_menu() {
        state.menu = None;
    }
    match message {
        Message::RoomEntry(message)
            if state.panels_are_closed()
                && !state.chat_actions.dialog_open()
                && !state.files.dialog_open() =>
        {
            let available = state.can_change_room();
            let opening = state.transition == Some(RoomTransition::Opening);
            match state.room_entry.update(message, available, opening) {
                Some(room_entry::Effect::Focus) => return room_entry::focus(),
                Some(room_entry::Effect::OpenRoom(request)) => state.open(request),
                Some(room_entry::Effect::CancelOpening) => state.leave(),
                None => {}
            }
        }
        Message::Settings(settings::Message::Open(_)) if !state.room_input_available() => {}
        Message::Settings(message) => {
            if message.confirms_restore() && state.drafts.flush(&mut state.workspace, true).is_err()
            {
                state.settings.report_restore_failed();
                return Task::none();
            }
            let task = state.settings.update(&mut state.workspace, message);
            return Task::batch([task.map(Message::Settings), state.close_when_idle()]);
        }
        Message::Contacts(contacts::Message::OpenRoom(room_id))
            if state.contacts.is_open() && state.can_change_room() =>
        {
            if state.saved.iter().any(|room| room.id == room_id) {
                let _ = state
                    .contacts
                    .update(&mut state.workspace, contacts::Message::Close);
                state.open(RoomRequest::Saved(room_id));
            }
        }
        Message::Contacts(message) if state.contacts.is_open() || state.room_input_available() => {
            return state
                .contacts
                .update(&mut state.workspace, message)
                .map(Message::Contacts);
        }
        Message::OpenHistory { all_rooms } if state.room_input_available() => {
            let scope = if all_rooms {
                Scope::All(
                    state
                        .saved
                        .iter()
                        .map(|room| SearchRoom {
                            id: room.id.clone(),
                            name: room.title.clone(),
                        })
                        .collect(),
                )
            } else if let Some(room) = &state.room {
                Scope::Room(SearchRoom {
                    id: room.id.clone(),
                    name: room.title.clone(),
                })
            } else {
                return Task::none();
            };
            return state.history_search.open(scope).map(Message::HistorySearch);
        }
        Message::HistorySearch(message) if state.history_search.is_open() => {
            return state
                .history_search
                .update(message)
                .map(Message::HistorySearch);
        }
        Message::ChatActions(message)
            if state.panels_are_closed()
                && !state.room_entry.is_open()
                && !state.files.dialog_open()
                && state.transition.is_none()
                && state.room.is_some() =>
        {
            if let Some(action) = state.chat_actions.update(message)
                && let Err(error) = state.workspace.chat_action(action)
            {
                state.chat_actions.complete(Err(error));
            }
        }
        Message::Reactions(message)
            if state.room_input_available()
                && state.transition.is_none()
                && state.room.is_some() =>
        {
            state.reactions.update(message, &mut state.workspace);
        }
        Message::Files(message)
            if state.panels_are_closed()
                && !state.room_entry.is_open()
                && !state.chat_actions.dialog_open()
                && state.transition.is_none()
                && state.room.is_some() =>
        {
            if let Some(request) = state.files.update(message) {
                let ticket = request.ticket;
                if let Err(error) = state.workspace.files(request) {
                    state.files.reject(ticket, error);
                }
            }
        }
        Message::OpenSaved(index) if state.can_change_room() && state.room_input_available() => {
            if let Some(room) = state.saved.get(index) {
                state.open(RoomRequest::Saved(room.id.clone()));
            }
        }
        Message::Leave
            if state.room_input_available()
                && state.transition != Some(RoomTransition::Leaving)
                && !state.sending
                && !state.voice_pending
                && !state.chat_actions.is_busy()
                && !state.reactions.is_busy()
                && !state.files.is_sending() =>
        {
            state.leave();
        }
        Message::Voice(request)
            if state.room_input_available()
                && state.room.is_some()
                && state.transition.is_none()
                && !state.voice_pending =>
        {
            match state.workspace.voice(request) {
                Ok(()) => state.voice_pending = true,
                Err(error) => state.status = Some((state.copy.room_error)(&error)),
            }
        }
        Message::Channel(channel) if state.room_input_available() && !state.sending => {
            if state.drafts.channel() != channel {
                state.chat_actions.clear_reply();
                state.drafts.select(channel);
                if let Some(room) = &state.room {
                    state.files.set_destination(Some(FileDestination {
                        room_id: room.id.clone(),
                        session_id: room.session_id,
                        channel,
                    }));
                }
            }
            return iced::widget::operation::snap_to_end(Id::new("chat"));
        }
        Message::Draft(draft)
            if state.room_input_available() && !state.sending && state.transition.is_none() =>
        {
            state.drafts.edit(draft);
        }
        Message::Send if state.can_send() => {
            let message = state.drafts.text().to_owned();
            match state.workspace.send(
                state.drafts.channel(),
                message,
                state.chat_actions.reply_target(),
            ) {
                Ok(()) => state.sending = true,
                Err(error) => state.status = Some((state.copy.room_error)(&error)),
            }
        }
        Message::CopyInvitation if state.room_input_available() => {
            if let Some(invitation) = state
                .room
                .as_ref()
                .and_then(|room| room.invitation.as_ref())
            {
                state.status = Some(state.copy.invite_copied.into());
                return clipboard::write(invitation.clone());
            }
        }
        Message::ToggleMenu(menu) if state.room_input_available() => {
            state.menu = (state.menu != Some(menu)).then_some(menu);
        }
        Message::DismissMenu => state.menu = None,
        Message::ToggleParticipants if state.room_input_available() => {
            state.participants_visible = !state.participants_visible;
        }
        Message::DismissStatus if state.room_input_available() => state.status = None,
        Message::Tick => {
            let mut delivery = None;
            if let Some(avatar) = state.settings.poll_avatar(&mut state.workspace) {
                state.account_avatar = avatar.map(avatar_image);
            }
            if state.settings.poll_backup(&mut state.workspace)
                || state.settings.restore_is_scheduled()
            {
                state.close_request = state.window;
            }
            state.settings.poll_voice(&mut state.workspace);
            if let Some(id) = state.settings.poll_storage() {
                state.files.forget_local_copy(&id);
            }
            let _ = state.drafts.flush(&mut state.workspace, false);
            state.history_search.poll();
            for _ in 0..MAX_EVENTS_PER_TICK {
                let Some(event) = state.workspace.poll_contact_event() else {
                    break;
                };
                state.contacts.apply(event);
            }
            if let Some(result) = state.settings.poll_profile(&mut state.workspace) {
                match result {
                    Ok(language) => {
                        state.copy = (state.copy_for_language)(language);
                        state.settings.set_copy(state.copy.settings);
                    }
                    Err(_) if state.close_request.take().is_some() => {
                        return state.settings.open_profile().map(Message::Settings);
                    }
                    Err(_) => {}
                }
            }
            let deadline = Instant::now() + Duration::from_millis(4);
            for _ in 0..MAX_EVENTS_PER_TICK {
                if Instant::now() >= deadline {
                    break;
                }
                let Some(event) = state.workspace.poll() else {
                    break;
                };
                if let Some(next) = state.apply_room_event(event) {
                    delivery = Some(next);
                }
            }
            if state.close_request.is_none() {
                state.chat_actions.refresh_shared_pins(&mut state.workspace);
            }
            if delivery.is_none() && !state.settings.allows_notifications() {
                delivery = state.notification_policy.dismiss();
            }
            return Task::batch([
                state.deliver_notification(delivery),
                state.close_when_idle(),
            ]);
        }
        Message::WindowFocused(focused) => {
            state.focused = focused;
            if focused {
                let delivery = state.notification_policy.dismiss();
                return Task::batch([
                    state.deliver_notification(delivery),
                    state.close_when_idle(),
                ]);
            }
        }
        Message::WindowResized(size) => {
            state.window_width = size.width * state.settings.interface_preferences().scale.factor();
        }
        Message::CloseRequested(id) => state.close_request = Some(id),
        Message::Activation(WindowActivationEvent::Opened(id)) => {
            state.window = Some(id);
            return state.activation.attach(id);
        }
        Message::Activation(WindowActivationEvent::Requested) => {
            if let Some(id) = state.window {
                return WindowActivation::restore(id);
            }
        }
        _ => {}
    }
    state.close_when_idle()
}

fn view<Workspace: RoomWorkspace, Exporter>(
    state: &MainWindow<Workspace, Exporter>,
) -> Element<'_, Message> {
    let copy = state.copy;
    if state.contacts.is_open() {
        return state.contacts.view(copy.contacts).map(Message::Contacts);
    }
    if let Some(panel) = state.history_search.view(copy.history_search) {
        return panel.map(Message::HistorySearch);
    }
    let content = match (&state.room, state.transition) {
        (_, Some(RoomTransition::Opening)) if !state.room_entry.is_open() => empty_workspace(
            state,
            column![
                text(copy.opening).size(19),
                button(copy.cancel)
                    .style(appearance::quiet)
                    .on_press(Message::Leave),
            ]
            .align_x(iced::Alignment::Center)
            .spacing(12)
            .into(),
        ),
        (Some(room), _) => chat::view(state, room),
        (None, _) => empty_workspace(state, text(copy.choose_room).size(19).into()),
    };
    let main = row![
        navigation::room_rail(state),
        navigation::separator(),
        navigation::sidebar(state),
        navigation::separator(),
        content,
    ]
    .width(Length::Fill)
    .height(Length::Fill);
    let mut layers = stack![main].width(Length::Fill).height(Length::Fill);
    let dialog = if let Some(panel) = state.settings.view(state.account_avatar.as_ref()) {
        Some(panel.map(Message::Settings))
    } else if state.room_entry.is_open() {
        let opening = (state.transition == Some(RoomTransition::Opening))
            .then_some(state.status.as_deref().unwrap_or(copy.opening));
        Some(
            state
                .room_entry
                .view(copy.room_entry, opening)
                .map(Message::RoomEntry),
        )
    } else if let Some(dialog) = state.chat_actions.view(copy.chat_actions) {
        Some(dialog.map(Message::ChatActions))
    } else {
        state
            .room
            .as_ref()
            .and_then(|room| {
                state.files.view(
                    copy.files,
                    &room.title,
                    copy.channels[channel_index(state.drafts.channel())],
                )
            })
            .map(|dialog| dialog.map(Message::Files))
    };
    if let Some(dialog) = dialog {
        layers = layers.push(opaque(
            container(dialog)
                .padding(16)
                .center(Length::Fill)
                .style(|_| container::background(Color::from_rgba(0.0, 0.0, 0.0, 0.62))),
        ));
    }
    layers.into()
}

fn empty_workspace<'a, Workspace, Exporter>(
    state: &'a MainWindow<Workspace, Exporter>,
    content: Element<'a, Message>,
) -> Element<'a, Message> {
    let mut body = column![].width(Length::Fill).height(Length::Fill);
    if let Some(status) = &state.status {
        body = body.push(chat::notice(status, state.copy.dismiss_notice));
    }
    container(body.push(container(content).center(Length::Fill).padding(20)))
        .width(Length::Fill)
        .height(Length::Fill)
        .style(appearance::chat)
        .into()
}
