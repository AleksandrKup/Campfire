use crate::{VoiceCopy, WindowActivation, WindowActivationEvent, room_voice};
use campfire_application::room::{
    RoomError, RoomEvent, RoomInfo, RoomMessage, RoomRequest, RoomWorkspace, TextChannel,
    VoiceRequest, VoiceState,
};
use iced::{
    Element, Length, Subscription, Task, Theme, clipboard, time,
    widget::{Id, button, column, container, row, scrollable, text, text_input},
    window,
};
use std::{
    cell::RefCell,
    collections::VecDeque,
    time::{Duration, Instant},
};

const MAX_VISIBLE_MESSAGES: usize = 240;
const MAX_EVENTS_PER_TICK: usize = 24;

pub struct SavedRoom {
    pub id: String,
    pub title: String,
}

#[derive(Clone, Copy)]
pub struct MainWindowCopy {
    pub rooms: &'static str,
    pub room_name: &'static str,
    pub create: &'static str,
    pub invite: &'static str,
    pub join: &'static str,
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
    pub room_error: fn(&RoomError) -> String,
}

pub fn run_main_window<Workspace: RoomWorkspace + 'static>(
    workspace: Workspace,
    saved: Vec<SavedRoom>,
    notice: Option<String>,
    copy: MainWindowCopy,
    activation: WindowActivation,
    icon: &[u8; 64 * 64 * 4],
) -> iced::Result {
    let icon = window::icon::from_rgba(icon.to_vec(), 64, 64).ok();
    // Application::run initializes this single native window once.
    let initial = RefCell::new(Some((workspace, saved, notice)));
    iced::application(
        move || {
            let (workspace, saved, notice) = initial
                .borrow_mut()
                .take()
                .expect("Iced initializes the desktop window once");
            MainWindow {
                workspace,
                copy,
                activation: activation.clone(),
                room: None,
                messages: VecDeque::new(),
                members: Vec::new(),
                saved,
                channel: TextChannel::default(),
                drafts: [String::new(), String::new(), String::new()],
                title: String::new(),
                invitation: String::new(),
                status: notice,
                transition: None,
                sending: false,
                voice: VoiceState::default(),
                voice_pending: false,
                window: None,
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
        ..window::Settings::default()
    })
    .theme(Theme::Dark)
    .subscription(subscriptions)
    .run()
}

struct MainWindow<Workspace> {
    workspace: Workspace,
    copy: MainWindowCopy,
    activation: WindowActivation,
    room: Option<RoomInfo>,
    messages: VecDeque<RoomMessage>,
    members: Vec<String>,
    saved: Vec<SavedRoom>,
    channel: TextChannel,
    drafts: [String; 3],
    title: String,
    invitation: String,
    status: Option<String>,
    transition: Option<RoomTransition>,
    sending: bool,
    voice: VoiceState,
    voice_pending: bool,
    window: Option<window::Id>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RoomTransition {
    Opening,
    Leaving,
}

impl<Workspace: RoomWorkspace> MainWindow<Workspace> {
    fn open(&mut self, request: RoomRequest) {
        if self.transition.is_some() || self.sending || self.voice_pending {
            return;
        }
        match self.workspace.open(request) {
            Ok(()) => {
                self.transition = Some(RoomTransition::Opening);
                self.status = Some(self.copy.opening.into());
            }
            Err(error) => self.status = Some((self.copy.room_error)(&error)),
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
                self.status = Some((self.copy.room_error)(&error));
            }
            RoomEvent::Left => {
                self.clear_room();
                self.transition = None;
                self.status = None;
            }
            RoomEvent::Closed(error) => {
                self.clear_room();
                self.transition = None;
                self.status = Some((self.copy.room_error)(&error));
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
        self.room.is_some()
            && self.transition.is_none()
            && !self.sending
            && !self.drafts[channel_index(self.channel)].trim().is_empty()
    }
}

#[derive(Clone, Debug)]
enum Message {
    RoomTitle(String),
    Invitation(String),
    Create,
    Join,
    OpenSaved(usize),
    Leave,
    Channel(TextChannel),
    Draft(String),
    Send,
    CopyInvitation,
    Voice(VoiceRequest),
    Tick,
    Activation(WindowActivationEvent),
}

fn channel_index(channel: TextChannel) -> usize {
    match channel {
        TextChannel::General => 0,
        TextChannel::Games => 1,
        TextChannel::Media => 2,
    }
}

fn subscriptions<Workspace: RoomWorkspace>(state: &MainWindow<Workspace>) -> Subscription<Message> {
    let interval = if state.transition.is_some() || state.room.is_some() {
        Duration::from_millis(90)
    } else {
        Duration::from_millis(350)
    };
    Subscription::batch([
        state.activation.subscription().map(Message::Activation),
        time::every(interval).map(|_| Message::Tick),
    ])
}

fn update<Workspace: RoomWorkspace>(
    state: &mut MainWindow<Workspace>,
    message: Message,
) -> Task<Message> {
    match message {
        Message::RoomTitle(title) => state.title = title,
        Message::Invitation(invitation) => state.invitation = invitation,
        Message::Create => state.open(RoomRequest::Create(state.title.clone())),
        Message::Join => state.open(RoomRequest::Join(state.invitation.clone())),
        Message::OpenSaved(index) => {
            if let Some(room) = state.saved.get(index) {
                state.open(RoomRequest::Saved(room.id.clone()));
            }
        }
        Message::Leave
            if state.transition != Some(RoomTransition::Leaving)
                && !state.sending
                && !state.voice_pending =>
        {
            match state.workspace.leave() {
                Ok(()) => state.transition = Some(RoomTransition::Leaving),
                Err(error) => state.status = Some((state.copy.room_error)(&error)),
            }
        }
        Message::Voice(request)
            if state.room.is_some() && state.transition.is_none() && !state.voice_pending =>
        {
            match state.workspace.voice(request) {
                Ok(()) => state.voice_pending = true,
                Err(error) => state.status = Some((state.copy.room_error)(&error)),
            }
        }
        Message::Channel(channel) if !state.sending => {
            state.channel = channel;
            return iced::widget::operation::snap_to_end(Id::new("chat"));
        }
        Message::Draft(draft) if !state.sending => {
            state.drafts[channel_index(state.channel)] = draft
        }
        Message::Send if state.can_send() => {
            let message = state.drafts[channel_index(state.channel)].clone();
            match state.workspace.send(state.channel, message) {
                Ok(()) => state.sending = true,
                Err(error) => state.status = Some((state.copy.room_error)(&error)),
            }
        }
        Message::CopyInvitation => {
            if let Some(invitation) = state
                .room
                .as_ref()
                .and_then(|room| room.invitation.as_ref())
            {
                return clipboard::write(invitation.clone());
            }
        }
        Message::Tick => {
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
    Task::none()
}

fn view<Workspace: RoomWorkspace>(state: &MainWindow<Workspace>) -> Element<'_, Message> {
    let copy = state.copy;
    let available = state.transition.is_none() && !state.sending && !state.voice_pending;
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
        text_input(copy.room_name, &state.title)
            .on_input(Message::RoomTitle)
            .padding(9),
        button(copy.create).on_press_maybe(
            (available && !state.title.trim().is_empty()).then_some(Message::Create)
        ),
        text_input(copy.invite, &state.invitation)
            .on_input(Message::Invitation)
            .padding(9),
        button(copy.join).on_press_maybe(
            (available && !state.invitation.trim().is_empty()).then_some(Message::Join)
        ),
        scrollable(saved).height(Length::Fill),
    ]
    .width(268)
    .padding(16)
    .spacing(12);
    let content = match (&state.room, state.transition) {
        (_, Some(RoomTransition::Opening)) => container(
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
    main.into()
}

fn chat<'a, Workspace: RoomWorkspace>(
    state: &'a MainWindow<Workspace>,
    room: &'a RoomInfo,
) -> Element<'a, Message> {
    let copy = state.copy;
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
                    .on_press_maybe((!state.sending).then_some(Message::Channel(channel))),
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
        .on_input_maybe((!state.sending && state.transition.is_none()).then_some(Message::Draft))
        .on_submit_maybe(can_send.then_some(Message::Send)),
        button(copy.send)
            .padding(10)
            .on_press_maybe(can_send.then_some(Message::Send)),
    ]
    .spacing(8);
    let header = row![
        text(&room.title).size(26).width(Length::Fill),
        button(copy.copy_invite)
            .on_press_maybe(room.invitation.is_some().then_some(Message::CopyInvitation)),
        button(copy.leave).on_press_maybe(
            (state.transition.is_none() && !state.sending && !state.voice_pending)
                .then_some(Message::Leave)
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
            state.transition.is_none() && !state.voice_pending,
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
