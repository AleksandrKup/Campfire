use crate::{ProfileCopy, VoiceCopy, WindowActivation, WindowActivationEvent, room_voice};
use campfire_application::{
    build_information::{BuildInformation, ReportExporter},
    profile::{Language, Preferences, Workspace as ProfileWorkspace},
    room::{
        RoomError, RoomEvent, RoomInfo, RoomMessage, RoomRequest, RoomWorkspace, TextChannel,
        VoiceRequest, VoiceState,
    },
};
use iced::{
    Color, Element, Length, Subscription, Task, Theme, clipboard, time,
    widget::{Id, button, column, container, opaque, row, scrollable, stack, text, text_input},
    window,
};
use std::{
    cell::RefCell,
    collections::VecDeque,
    time::{Duration, Instant},
};

mod room_entry;
mod settings;
pub use room_entry::RoomEntryCopy;
pub use settings::SettingsCopy;

const MAX_VISIBLE_MESSAGES: usize = 240;
const MAX_EVENTS_PER_TICK: usize = 24;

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
    pub choose_room: &'static str,
    pub opening: &'static str,
    pub members: fn(usize) -> String,
    pub no_messages: &'static str,
    pub write_message: &'static str,
    pub send: &'static str,
    pub you: &'static str,
    pub channels: [&'static str; 3],
    pub voice: VoiceCopy,
    pub settings: SettingsCopy,
    pub room_error: fn(&RoomError) -> String,
}

pub struct MainWindowSetup {
    pub saved: Vec<SavedRoom>,
    pub notice: Option<String>,
    pub preferences: Preferences,
    pub profile_copy: [ProfileCopy; 2],
    pub copy_for_language: fn(Language) -> MainWindowCopy,
    pub build_information: fn() -> &'static BuildInformation,
}

pub fn run_main_window(
    workspace: impl RoomWorkspace + ProfileWorkspace + 'static,
    report_exporter: impl ReportExporter + 'static,
    setup: MainWindowSetup,
    activation: WindowActivation,
    icon: &[u8; 64 * 64 * 4],
) -> iced::Result {
    let icon = window::icon::from_rgba(icon.to_vec(), 64, 64).ok();
    // Application::run initializes this single native window once.
    let initial = RefCell::new(Some((workspace, report_exporter, setup)));
    iced::application(
        move || {
            let (workspace, report_exporter, setup) = initial
                .borrow_mut()
                .take()
                .expect("Iced initializes the desktop window once");
            let copy = (setup.copy_for_language)(setup.preferences.language);
            MainWindow {
                workspace,
                copy,
                copy_for_language: setup.copy_for_language,
                activation: activation.clone(),
                room: None,
                messages: VecDeque::new(),
                members: Vec::new(),
                saved: setup.saved,
                channel: TextChannel::default(),
                drafts: [String::new(), String::new(), String::new()],
                room_entry: room_entry::Dialog::default(),
                status: setup.notice,
                transition: None,
                sending: false,
                voice: VoiceState::default(),
                voice_pending: false,
                window: None,
                close_request: None,
                settings: settings::Panels::new(
                    setup.preferences,
                    setup.profile_copy,
                    setup.build_information,
                    report_exporter,
                    copy.settings,
                ),
            }
        },
        update,
        view,
    )
    .title("Campfire")
    .window(window::Settings {
        size: iced::Size::new(1380.0, 900.0),
        min_size: Some(iced::Size::new(1000.0, 650.0)),
        icon,
        exit_on_close_request: false,
        ..window::Settings::default()
    })
    .theme(Theme::Dark)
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
    members: Vec<String>,
    saved: Vec<SavedRoom>,
    channel: TextChannel,
    drafts: [String; 3],
    room_entry: room_entry::Dialog,
    status: Option<String>,
    transition: Option<RoomTransition>,
    sending: bool,
    voice: VoiceState,
    voice_pending: bool,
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
            && let Some(id) = self.close_request.take()
        {
            return window::close(id);
        }
        Task::none()
    }

    fn can_change_room(&self) -> bool {
        self.transition.is_none() && !self.sending && !self.voice_pending
    }

    fn room_input_available(&self) -> bool {
        !self.room_entry.is_open() && !self.settings.is_open()
    }

    fn open(&mut self, request: RoomRequest) {
        match self.workspace.open(request) {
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
        match self.workspace.leave() {
            Ok(()) => {
                self.transition = Some(RoomTransition::Leaving);
                self.room_entry.dismiss();
            }
            Err(error) => self.show_open_error(error),
        }
    }

    fn apply_room_event(&mut self, event: RoomEvent) {
        if self.transition == Some(RoomTransition::Leaving) && !matches!(event, RoomEvent::Left) {
            return;
        }
        match event {
            RoomEvent::Opened { room, history } => {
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
                self.channel = TextChannel::default();
                self.drafts.iter_mut().for_each(String::clear);
                self.members.clear();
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
            RoomEvent::Members(members) => self.members = members,
            RoomEvent::Message(message) => {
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
            RoomEvent::Status(status) => self.status = Some(status),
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
            RoomEvent::SendAccepted => {
                self.drafts[channel_index(self.channel)].clear();
                self.sending = false;
            }
            RoomEvent::SendFailed(error) => {
                self.sending = false;
                self.status = Some((self.copy.room_error)(&error));
            }
        }
    }

    fn clear_room(&mut self) {
        self.room = None;
        self.members.clear();
        self.messages.clear();
        self.sending = false;
        self.voice = VoiceState::default();
        self.voice_pending = false;
    }

    fn can_send(&self) -> bool {
        self.room_input_available()
            && self.room.is_some()
            && self.transition.is_none()
            && !self.sending
            && !self.drafts[channel_index(self.channel)].trim().is_empty()
    }
}

#[derive(Clone, Debug)]
enum Message {
    RoomEntry(room_entry::Message),
    Settings(settings::Message),
    OpenSaved(usize),
    Leave,
    Channel(TextChannel),
    Draft(String),
    Send,
    CopyInvitation,
    Voice(VoiceRequest),
    Tick,
    CloseRequested(window::Id),
    Activation(WindowActivationEvent),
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
    let interval =
        if state.transition.is_some() || state.room.is_some() || state.settings.is_writing() {
            Duration::from_millis(90)
        } else {
            Duration::from_millis(350)
        };
    Subscription::batch([
        state.activation.subscription().map(Message::Activation),
        window::close_requests().map(Message::CloseRequested),
        time::every(interval).map(|_| Message::Tick),
        if state.settings.is_open() {
            settings::shortcuts().map(Message::Settings)
        } else if state.room_entry.is_open() {
            room_entry::shortcuts().map(Message::RoomEntry)
        } else {
            Subscription::none()
        },
    ])
}

fn update<Workspace: RoomWorkspace + ProfileWorkspace, Exporter: ReportExporter>(
    state: &mut MainWindow<Workspace, Exporter>,
    message: Message,
) -> Task<Message> {
    match message {
        Message::RoomEntry(message) if !state.settings.is_open() => {
            let available = state.can_change_room();
            let opening = state.transition == Some(RoomTransition::Opening);
            match state.room_entry.update(message, available, opening) {
                Some(room_entry::Effect::Focus) => return room_entry::focus(),
                Some(room_entry::Effect::OpenRoom(request)) => state.open(request),
                Some(room_entry::Effect::CancelOpening) => state.leave(),
                None => {}
            }
        }
        Message::Settings(settings::Message::Open(_)) if state.room_entry.is_open() => {}
        Message::Settings(message) => {
            let task = state.settings.update(&mut state.workspace, message);
            return Task::batch([task.map(Message::Settings), state.close_when_idle()]);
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
                && !state.voice_pending =>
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
            state.channel = channel;
            return iced::widget::operation::snap_to_end(Id::new("chat"));
        }
        Message::Draft(draft) if state.room_input_available() && !state.sending => {
            state.drafts[channel_index(state.channel)] = draft
        }
        Message::Send if state.can_send() => {
            let message = state.drafts[channel_index(state.channel)].clone();
            match state.workspace.send(state.channel, message) {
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
                return clipboard::write(invitation.clone());
            }
        }
        Message::Tick => {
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
                state.apply_room_event(event);
            }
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
    if let Some(panel) = state.settings.view() {
        return panel.map(Message::Settings);
    }
    let available = state.can_change_room() && !state.room_entry.is_open();
    let saved =
        state
            .saved
            .iter()
            .enumerate()
            .fold(column![].spacing(4), |sidebar, (index, room)| {
                sidebar.push(
                    button(text(&room.title))
                        .width(Length::Fill)
                        .on_press_maybe(available.then_some(Message::OpenSaved(index))),
                )
            });
    let sidebar = column![
        text(copy.rooms).size(23),
        button(copy.room_entry.add_room)
            .width(Length::Fill)
            .on_press_maybe(available.then_some(Message::RoomEntry(room_entry::Message::Open))),
        scrollable(saved).height(Length::Fill),
        state.settings.navigation(available).map(Message::Settings),
    ]
    .width(268)
    .padding(16)
    .spacing(12);
    let content = match (&state.room, state.transition) {
        (_, Some(RoomTransition::Opening)) if !state.room_entry.is_open() => container(
            column![
                text(copy.opening).size(24),
                button(copy.cancel).on_press(Message::Leave),
            ]
            .spacing(12),
        )
        .center(Length::Fill)
        .into(),
        (Some(room), _) => chat(state, room),
        (None, _) => container(text(copy.choose_room).size(24))
            .center(Length::Fill)
            .into(),
    };
    let mut main = column![
        row![container(sidebar).style(container::bordered_box), content]
            .height(Length::Fill)
            .spacing(16)
    ]
    .spacing(8)
    .padding(12);
    if let Some(status) = &state.status {
        main = main.push(text(status));
    }
    let mut layers = stack![main].width(Length::Fill).height(Length::Fill);
    if state.room_entry.is_open() {
        let opening = (state.transition == Some(RoomTransition::Opening))
            .then_some(state.status.as_deref().unwrap_or(copy.opening));
        let dialog = state
            .room_entry
            .view(copy.room_entry, opening)
            .map(Message::RoomEntry);
        layers =
            layers.push(opaque(container(dialog).center(Length::Fill).style(|_| {
                container::background(Color::from_rgba(0.0, 0.0, 0.0, 0.62))
            })));
    }
    layers.into()
}

fn chat<'a, Workspace: RoomWorkspace, Exporter>(
    state: &'a MainWindow<Workspace, Exporter>,
    room: &'a RoomInfo,
) -> Element<'a, Message> {
    let copy = state.copy;
    let main_interactive = !state.room_entry.is_open();
    let channels = TextChannel::ALL
        .into_iter()
        .fold(row![].spacing(6), |row, channel| {
            row.push(
                button(copy.channels[channel_index(channel)])
                    .style(if state.channel == channel {
                        button::primary
                    } else {
                        button::secondary
                    })
                    .on_press_maybe(
                        (main_interactive && !state.sending).then_some(Message::Channel(channel)),
                    ),
            )
        });
    let mut messages = column![].spacing(10).padding(8);
    if !state
        .messages
        .iter()
        .any(|message| message.channel == state.channel && !message.text.is_empty())
    {
        messages = messages.push(text(copy.no_messages));
    }
    for message in state
        .messages
        .iter()
        .filter(|message| message.channel == state.channel && !message.text.is_empty())
    {
        let author = if message.own {
            copy.you
        } else {
            &message.author
        };
        messages = messages.push(column![text(author).size(14), text(&message.text)].spacing(3));
    }
    let can_send = state.can_send();
    let scroll = scrollable(messages)
        .id(Id::new("chat"))
        .anchor_bottom()
        .height(Length::Fill);
    let composer = row![
        text_input(
            copy.write_message,
            &state.drafts[channel_index(state.channel)]
        )
        .padding(11)
        .on_input_maybe(
            (main_interactive && !state.sending && state.transition.is_none())
                .then_some(Message::Draft)
        )
        .on_submit_maybe(can_send.then_some(Message::Send)),
        button(copy.send)
            .padding(10)
            .on_press_maybe(can_send.then_some(Message::Send)),
    ]
    .spacing(8);
    let header = row![
        text(&room.title).size(26).width(Length::Fill),
        button(copy.copy_invite).on_press_maybe(
            (main_interactive && room.invitation.is_some()).then_some(Message::CopyInvitation)
        ),
        button(copy.leave).on_press_maybe(
            (main_interactive && state.can_change_room()).then_some(Message::Leave)
        ),
    ]
    .spacing(10);
    let member_list = state.members.iter().fold(
        column![text((copy.members)(state.members.len())).size(17)].spacing(9),
        |list, member| list.push(text(member)),
    );
    column![
        header,
        room_voice::controls(
            state.voice,
            main_interactive && state.transition.is_none() && !state.voice_pending,
            copy.voice,
        )
        .map(Message::Voice),
        channels,
        row![
            container(scroll)
                .width(Length::Fill)
                .style(container::bordered_box),
            scrollable(member_list).width(170).height(Length::Fill),
        ]
        .spacing(12)
        .height(Length::Fill),
        composer
    ]
    .width(Length::Fill)
    .padding(12)
    .spacing(12)
    .into()
}
