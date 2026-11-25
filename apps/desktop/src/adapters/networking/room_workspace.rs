//! Run room chat and voice behind the Application workspace port.

use super::{
    contacts,
    desktop::{ContactsConnection, RoomConnection, start_contacts},
    room::{Command, Event, InvitationLifetime, Invite, Presence},
};
use crate::{
    chat::{ChatMessage, MAX_CHAT_MESSAGE_BYTES, MessageKey, revisions::MessageChange},
    history::{HistoryService, message_changes::SaveEvent, timeline::Index},
    localization::tr,
    media::audio::workspace::WorkspaceVoice,
    profile_settings::{self, SavedRoom, Settings},
    storage::DataPaths,
};
use campfire_application::{
    history::MessageChangeJob,
    profile::{Preferences, SaveError, Workspace as ProfileWorkspace},
    room::{
        RoomError, RoomEvent, RoomInfo, RoomMessage, RoomRequest, RoomWorkspace, TextChannel,
        VoiceChannel, VoiceRequest, VoiceState,
    },
    session::{EventSource, QueueUnavailable},
};
use std::{
    collections::VecDeque,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, SyncSender, TryRecvError, TrySendError},
    },
    thread::{self, JoinHandle},
    time::Duration,
};

const POLL_INTERVAL: Duration = Duration::from_millis(20);
const EVENTS_PER_TICK: usize = 24;
const MAX_MESSAGE_CHANGES: usize = 64;

pub(crate) struct DesktopRoomWorkspace {
    commands: SyncSender<Intent>,
    events: Receiver<RoomEvent>,
    preferences_save: Option<Receiver<Result<(), SaveError>>>,
    stopping: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

enum Intent {
    Open(RoomRequest),
    Leave,
    Send(TextChannel, String),
    Voice(VoiceRequest),
    SavePreferences {
        preferences: Preferences,
        complete: SyncSender<Result<(), SaveError>>,
    },
}

impl DesktopRoomWorkspace {
    pub(crate) fn new(paths: DataPaths, settings: Settings) -> std::io::Result<Self> {
        let (commands, requests) = mpsc::sync_channel(16);
        let (sender, events) = mpsc::sync_channel(64);
        let stopping = Arc::new(AtomicBool::new(false));
        let output = Output {
            sender,
            stopping: stopping.clone(),
        };
        let worker = thread::Builder::new()
            .name("campfire-room-workspace".into())
            .spawn(move || {
                crate::localization::select(&settings.interface_language);
                let contacts = start_contacts(&paths.settings, &settings);
                let history = crate::history::start(paths.chats.clone());
                Controller {
                    output,
                    paths,
                    settings,
                    contacts,
                    contact_address: None,
                    contact_profile_pending: false,
                    history,
                    room: None,
                }
                .run(requests);
            })?;
        Ok(Self {
            commands,
            events,
            preferences_save: None,
            stopping,
            worker: Some(worker),
        })
    }

    fn queue(&self, intent: Intent) -> Result<(), QueueUnavailable> {
        self.commands.try_send(intent).map_err(|error| match error {
            TrySendError::Full(_) => QueueUnavailable::Full,
            TrySendError::Disconnected(_) => QueueUnavailable::Closed,
        })
    }
}

impl RoomWorkspace for DesktopRoomWorkspace {
    fn open(&mut self, request: RoomRequest) -> Result<(), RoomError> {
        self.queue(Intent::Open(request)).map_err(RoomError::Queue)
    }

    fn leave(&mut self) -> Result<(), RoomError> {
        self.queue(Intent::Leave).map_err(RoomError::Queue)
    }

    fn send(&mut self, channel: TextChannel, text: String) -> Result<(), RoomError> {
        self.queue(Intent::Send(channel, text))
            .map_err(RoomError::Queue)
    }

    fn voice(&mut self, request: VoiceRequest) -> Result<(), RoomError> {
        self.queue(Intent::Voice(request)).map_err(RoomError::Queue)
    }

    fn poll(&mut self) -> Option<RoomEvent> {
        self.events.try_recv().ok()
    }
}

impl ProfileWorkspace for DesktopRoomWorkspace {
    fn save_preferences(&mut self, preferences: Preferences) -> Result<(), QueueUnavailable> {
        if self.preferences_save.is_some() {
            return Err(QueueUnavailable::Full);
        }
        let (complete, result) = mpsc::sync_channel(1);
        self.queue(Intent::SavePreferences {
            preferences,
            complete,
        })?;
        self.preferences_save = Some(result);
        Ok(())
    }

    fn poll_preferences_save(&mut self) -> Option<Result<(), SaveError>> {
        let result = match self.preferences_save.as_ref()?.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => Err(SaveError::WorkspaceClosed),
        };
        self.preferences_save = None;
        Some(result)
    }
}

impl Drop for DesktopRoomWorkspace {
    fn drop(&mut self) {
        self.stopping.store(true, Ordering::Relaxed);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

struct Output {
    sender: SyncSender<RoomEvent>,
    stopping: Arc<AtomicBool>,
}

impl Output {
    fn stopping(&self) -> bool {
        self.stopping.load(Ordering::Relaxed)
    }

    fn send(&self, mut event: RoomEvent) {
        while !self.stopping() {
            match self.sender.try_send(event) {
                Ok(()) | Err(TrySendError::Disconnected(_)) => return,
                Err(TrySendError::Full(waiting)) => {
                    event = waiting;
                    thread::sleep(Duration::from_millis(2));
                }
            }
        }
    }
}

struct Controller {
    output: Output,
    paths: DataPaths,
    settings: Settings,
    contacts: ContactsConnection,
    contact_address: Option<iroh::EndpointAddr>,
    contact_profile_pending: bool,
    history: HistoryService,
    room: Option<Session>,
}

struct Session {
    connection: RoomConnection,
    name: Option<String>,
    room: Option<RoomInfo>,
    opening_status: Option<String>,
    own_id: String,
    index: Index,
    publish_invitation: bool,
    changes: VecDeque<(String, MessageChange)>,
    saving_change: Option<Box<dyn MessageChangeJob<Event = SaveEvent>>>,
    voice: WorkspaceVoice,
    published_voice: Option<(VoiceState, bool)>,
    room_name_pending: bool,
}

impl Drop for Session {
    fn drop(&mut self) {
        self.voice.stop(&self.connection);
    }
}

impl Controller {
    fn run(mut self, requests: Receiver<Intent>) {
        while !self.output.stopping() {
            let timeout = if self.room.is_some() {
                POLL_INTERVAL
            } else {
                Duration::from_millis(100)
            };
            match requests.recv_timeout(timeout) {
                Ok(Intent::Open(request)) => {
                    if let Err(error) = self.open(request) {
                        self.output.send(RoomEvent::OpenFailed(error));
                    }
                }
                Ok(Intent::Leave) => {
                    self.room.take();
                    self.output.send(RoomEvent::Left);
                }
                Ok(Intent::Send(channel, text)) => {
                    let event = match self.send(channel, text) {
                        Ok(()) => RoomEvent::SendAccepted,
                        Err(error) => RoomEvent::SendFailed(error),
                    };
                    self.output.send(event);
                }
                Ok(Intent::Voice(request)) => self.apply_voice(request),
                Ok(Intent::SavePreferences {
                    preferences,
                    complete,
                }) => {
                    let _ = complete.try_send(self.save_preferences(preferences));
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
            self.poll_contacts();
            self.poll_room();
        }
        self.room.take();
        let _ = self.contacts.stop_and_wait();
    }

    fn open(&mut self, request: RoomRequest) -> Result<(), RoomError> {
        let parse_invite = |code: &str| -> Result<Invite, RoomError> {
            let invitation = Invite::parse(code)
                .map_err(|error| RoomError::InvalidInvitation(error.to_string()))?;
            if invitation.private_call_members.is_some() {
                return Err(RoomError::PrivateInvitation);
            }
            Ok(invitation)
        };
        let (invite, name) = match request {
            RoomRequest::Create(name) => {
                let name: String = name.trim().chars().take(60).collect();
                if name.is_empty() {
                    return Err(RoomError::InvalidTitle);
                }
                (None, Some(name))
            }
            RoomRequest::Join(code) => (Some(parse_invite(&code)?), None),
            RoomRequest::Saved(id) => {
                let saved = self
                    .settings
                    .rooms
                    .iter()
                    .find(|saved| saved.id == id)
                    .ok_or(RoomError::MissingSavedRoom)?;
                (Some(parse_invite(&saved.invite)?), Some(saved.name.clone()))
            }
        };
        self.room.take();
        let room_id = invite.as_ref().map(Invite::room_id);
        let connection = self.contacts.open_room(
            self.paths.settings.clone(),
            self.settings.room_display_name(room_id.as_deref()),
            invite,
            self.settings.network_mode,
            None,
            self.history.clone(),
        );
        self.room = Some(Session {
            connection,
            name,
            room: None,
            opening_status: None,
            own_id: String::new(),
            index: Default::default(),
            publish_invitation: false,
            changes: VecDeque::new(),
            saving_change: None,
            voice: WorkspaceVoice::default(),
            published_voice: None,
            room_name_pending: false,
        });
        self.output
            .send(RoomEvent::Status(tr!(connecting_to_room).into()));
        Ok(())
    }

    fn send(&self, channel: TextChannel, mut text: String) -> Result<(), RoomError> {
        let Some(session) = self.room.as_ref().filter(|session| session.room.is_some()) else {
            return Err(RoomError::NotConnected);
        };
        text.truncate(text.trim_end().len());
        if text.is_empty() {
            return Err(RoomError::EmptyMessage);
        }
        if text.len() > MAX_CHAT_MESSAGE_BYTES {
            return Err(RoomError::MessageTooLong);
        }
        session
            .connection
            .commands()
            .try_send(Command::Text {
                channel,
                text,
                media: None,
                reply_to: None,
            })
            .map_err(RoomError::Queue)
    }

    fn poll_contacts(&mut self) {
        if self.contact_profile_pending {
            self.contact_profile_pending = matches!(
                self.contacts.commands().try_send_with(&mut || {
                    contacts::Command::Profile(self.settings.contact_profile())
                }),
                Err(QueueUnavailable::Full)
            );
        }
        for _ in 0..EVENTS_PER_TICK {
            match self.contacts.try_event() {
                Some(contacts::Event::Ready(address)) => {
                    if let Some(session) = &self.room {
                        session.connection.publish_contact(address.clone());
                    }
                    self.contact_address = Some(address);
                }
                Some(contacts::Event::Status(status)) => {
                    self.output.send(RoomEvent::Status(status))
                }
                Some(_) => {}
                None => break,
            }
        }
    }

    fn save_preferences(&mut self, preferences: Preferences) -> Result<(), SaveError> {
        let name_changed = profile_settings::save_preferences(
            &self.paths.settings,
            &mut self.settings,
            preferences,
        )
        .map_err(|error| {
            eprintln!("profile settings: {error:#}");
            SaveError::Persist
        })?;
        crate::localization::select(&self.settings.interface_language);
        if name_changed {
            self.contact_profile_pending = true;
            if let Some(room) = &mut self.room {
                room.room_name_pending = true;
            }
        }
        Ok(())
    }

    fn apply_voice(&mut self, request: VoiceRequest) {
        let Some(session) = self.room.as_mut().filter(|session| session.room.is_some()) else {
            self.output.send(RoomEvent::VoiceFailed {
                error: RoomError::NotConnected,
                state: VoiceState::default(),
            });
            return;
        };
        let result = if request == VoiceRequest::SetMuted(false) && self.settings.push_to_talk {
            Err(RoomError::PushToTalkUnavailable)
        } else {
            session
                .voice
                .apply(request, &session.connection, &self.settings)
                .map_err(RoomError::Voice)
        };
        session.publish_presence(&self.settings);
        let state = session.voice.state();
        match result {
            Ok(()) => {
                self.output.send(RoomEvent::VoiceChanged(state));
                if let VoiceRequest::Join(channel) = request {
                    self.remember_voice_channel(channel);
                }
            }
            Err(error) => self.output.send(RoomEvent::VoiceFailed { error, state }),
        }
    }

    fn remember_voice_channel(&mut self, channel: VoiceChannel) {
        let Some(room) = self.room.as_ref().and_then(|session| session.room.as_ref()) else {
            return;
        };
        if self.settings.selected_voice_channels.get(&room.id) == Some(&channel) {
            return;
        }
        let previous = self
            .settings
            .selected_voice_channels
            .insert(room.id.clone(), channel);
        if let Err(error) = profile_settings::save(&self.paths.settings, &self.settings) {
            if let Some(previous) = previous {
                self.settings
                    .selected_voice_channels
                    .insert(room.id.clone(), previous);
            } else {
                self.settings.selected_voice_channels.remove(&room.id);
            }
            eprintln!("voice channel settings: {error:#}");
            self.output
                .send(RoomEvent::Status(tr!(could_not_save_settings).into()));
        }
    }

    fn poll_room(&mut self) {
        for _ in 0..EVENTS_PER_TICK {
            let Some(session) = &mut self.room else {
                return;
            };
            let event = match session.connection.try_room_event() {
                Ok(event) => event,
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    let detail = session.opening_status.take();
                    self.room.take();
                    self.output.send(RoomEvent::Closed(RoomError::Disconnected));
                    if let Some(detail) = detail {
                        self.output.send(RoomEvent::Status(detail));
                    }
                    return;
                }
            };
            match event {
                Event::AccessRevoked => {
                    self.room.take();
                    self.output
                        .send(RoomEvent::Closed(RoomError::AccessRevoked));
                    return;
                }
                event => self.apply_event(event),
            }
        }
        if let Some(session) = &mut self.room {
            session.flush_admissions();
            if let Some(error) = session.voice.poll(&self.settings) {
                self.output.send(RoomEvent::Status(error));
            }
            session.publish_presence(&self.settings);
            session.poll_changes(&self.history, &self.output);
        }
    }

    fn apply_event(&mut self, event: Event) {
        let Some(session) = &mut self.room else {
            return;
        };
        match event {
            Event::Ready { mut invite, own_id } => {
                if let Some(address) = &self.contact_address {
                    session.connection.publish_contact(address.clone());
                }
                session.own_id = own_id;
                if let Some(name) = session.name.take() {
                    invite.name = name;
                }
                let id = invite.room_id();
                session.opening_status = None;
                session.publish_invitation = invite.host.id.to_string() == session.own_id
                    && !invite.validity.automatic_admission;
                let save = remember_invitation(&self.paths, &mut self.settings, &invite);
                let room = RoomInfo {
                    id: id.clone(),
                    title: invite.name,
                    invitation: if session.publish_invitation {
                        None
                    } else {
                        save.code
                    },
                };
                let snapshot = session.connection.take_initial_history(&id);
                let (history, history_error) = match snapshot {
                    Some(Ok(startup)) => {
                        session.index = startup.index;
                        let history = startup
                            .recent
                            .into_iter()
                            .flatten()
                            .map(|record| message_view(record.message, &session.own_id))
                            .collect();
                        (history, None)
                    }
                    Some(Err(error)) => (Vec::new(), Some(error.to_string())),
                    None => (Vec::new(), None),
                };
                session.room = Some(room.clone());
                self.output.send(RoomEvent::Opened { room, history });
                if let Some(error) = save.error.or(history_error) {
                    self.output.send(RoomEvent::Status(error));
                }
            }
            Event::InvitationUpdated(mut invite) => {
                let Some(room) = session
                    .room
                    .as_mut()
                    .filter(|room| room.id == invite.room_id())
                else {
                    return;
                };
                invite.name.clone_from(&room.title);
                let save = remember_invitation(&self.paths, &mut self.settings, &invite);
                if let Some(code) = save.code {
                    room.invitation = Some(code.clone());
                    self.output.send(RoomEvent::Invitation(code));
                }
                if let Some(error) = save.error {
                    self.output.send(RoomEvent::Status(error));
                }
            }
            Event::AdmissionRequested { id, .. } => {
                session.connection.queue_automatic_admission(id)
            }
            Event::AdmissionFinished(id) => session.connection.finish_admission(&id),
            Event::Members(members) => self.output.send(RoomEvent::Members(
                members.into_iter().map(|member| member.name).collect(),
            )),
            Event::Message(message) => {
                let location = session
                    .connection
                    .take_history_location(&MessageKey::from(&message));
                let received_at = location.map_or_else(crate::clock::timestamp, |(_, at)| at);
                if session.index.add(
                    &message,
                    location.and_then(|(offset, _)| offset),
                    received_at,
                ) {
                    self.output
                        .send(RoomEvent::Message(message_view(message, &session.own_id)));
                } else if let Ok(Some(change)) = MessageChange::from_snapshot(&message) {
                    session.queue_change(message.author, change);
                }
            }
            Event::MessageChanged { author, change } => session.queue_change(author, change),
            Event::Status(status) => {
                if session.room.is_none() {
                    session.opening_status = (!status.is_empty()).then(|| status.clone());
                }
                self.output.send(RoomEvent::Status(status));
            }
            _ => {}
        }
    }
}

impl Session {
    fn publish_presence(&mut self, settings: &Settings) {
        let state = self.voice.state();
        let speaking = self.voice.speaking();
        let advertised = (state, speaking);
        let named_room = self.room.as_ref().filter(|_| self.room_name_pending);
        if named_room.is_none()
            && (self.published_voice == Some(advertised)
                || (self.published_voice.is_none() && state.channel.is_none()))
        {
            return;
        }
        if self
            .connection
            .commands()
            .try_send_with(&mut || {
                let mut profile = settings.profile_presence.clone();
                profile.activity = None;
                Command::Presence(Presence {
                    profile,
                    display_name: named_room.map(|room| settings.room_display_name(Some(&room.id))),
                    muted: state.muted,
                    deafened: state.deafened,
                    speaking,
                    ..Presence::default()
                })
            })
            .is_ok()
        {
            self.published_voice = Some(advertised);
            if named_room.is_some() {
                self.room_name_pending = false;
            }
        }
    }

    fn flush_admissions(&mut self) {
        if self.publish_invitation
            && self
                .connection
                .commands()
                .try_send(Command::CreateInvitation(InvitationLifetime::default()))
                .is_ok()
        {
            self.publish_invitation = false;
        }
        self.connection.retry_automatic_admissions();
    }

    fn queue_change(&mut self, author: String, change: MessageChange) {
        if self.changes.len() < MAX_MESSAGE_CHANGES
            && self
                .index
                .row(&MessageKey::from_parts(&author, &change.message_id))
                .is_some()
        {
            self.changes.push_back((author, change));
        }
    }

    fn poll_changes(&mut self, history: &HistoryService, output: &Output) {
        if let Some(event) = self.saving_change.as_ref().and_then(|job| job.poll()) {
            self.saving_change = None;
            match event {
                SaveEvent::Saved(message) => {
                    if message.is_deleted() {
                        self.index.mark_deleted(&MessageKey::from(message.as_ref()));
                    }
                    output.send(RoomEvent::Message(message_view(*message, &self.own_id)));
                }
                SaveEvent::Failed(error) => output.send(RoomEvent::Status(error)),
            }
        }
        if self.saving_change.is_none()
            && let Some(room) = &self.room
            && let Some((author, change)) = self.changes.pop_front()
        {
            match history.save_message_change(room.id.clone(), author, change) {
                Ok(job) => self.saving_change = Some(job),
                Err(error) => output.send(RoomEvent::Status(error.to_string())),
            }
        }
    }
}

struct RememberedInvitation {
    code: Option<String>,
    error: Option<String>,
}

fn remember_invitation(
    paths: &DataPaths,
    settings: &mut Settings,
    invite: &Invite,
) -> RememberedInvitation {
    let code = match invite.encode() {
        Ok(code) => code,
        Err(error) => {
            return RememberedInvitation {
                code: None,
                error: Some(error.to_string()),
            };
        }
    };
    SavedRoom {
        id: invite.room_id(),
        name: invite.name.clone(),
        invite: code.clone(),
    }
    .remember(&mut settings.rooms, &mut settings.last_invite);
    let error = profile_settings::save(&paths.settings, settings)
        .err()
        .map(|error| error.to_string());
    RememberedInvitation {
        code: Some(code),
        error,
    }
}

fn message_view(message: ChatMessage, own_id: &str) -> RoomMessage {
    let text = if message.is_deleted() {
        tr!(message_deleted_2).into()
    } else if message.text.is_empty() {
        message.file_names()
    } else {
        message.text
    };
    RoomMessage {
        own: message.author == own_id,
        author_id: message.author,
        id: message.id,
        author: message.name,
        text,
        channel: message.channel,
    }
}
