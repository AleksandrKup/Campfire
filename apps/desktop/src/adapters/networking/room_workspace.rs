//! Run room chat and voice behind the Application workspace port.

use super::{
    contacts as contacts_actor,
    desktop::{ContactsConnection, RoomConnection, start_contacts},
    room::{Command, Event, InvitationLifetime, Invite, Presence},
};
use crate::{
    chat::{
        ChatMessage, MAX_CHAT_MESSAGE_BYTES, MessageKey, replies::ReplyReference,
        revisions::MessageChange,
    },
    history::{HistoryService, timeline::Index},
    localization::tr,
    media::audio::workspace::WorkspaceVoice,
    profile_settings::{self, SavedRoom, Settings},
    storage::DataPaths,
};
use campfire_application::{
    chat::drafts::RoomDraftSnapshot,
    chat::room_actions::{ChatAction, ChatActionError, MessageTarget},
    contacts as contact_workspace,
    profile::{Preferences, SaveError, Workspace as ProfileWorkspace},
    room::{
        RoomError, RoomEvent, RoomInfo, RoomMessage, RoomRequest, RoomWorkspace, TextChannel,
        VoiceChannel, VoiceRequest, VoiceState,
    },
    session::{EventSource, QueueUnavailable},
};

mod chat_actions;
mod contacts;
use std::{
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

pub(crate) struct DesktopRoomWorkspace {
    commands: SyncSender<Intent>,
    events: Receiver<RoomEvent>,
    contact_events: Receiver<contact_workspace::Event>,
    preferences_save: Option<Receiver<Result<(), SaveError>>>,
    stopping: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

enum Intent {
    Open(RoomRequest),
    Leave,
    SaveDrafts {
        room_id: String,
        drafts: RoomDraftSnapshot,
    },
    Send(TextChannel, String, Option<MessageTarget>),
    ChatAction(ChatAction),
    Voice(VoiceRequest),
    Contact(contact_workspace::Request),
    SavePreferences {
        preferences: Preferences,
        complete: SyncSender<Result<(), SaveError>>,
    },
}

impl DesktopRoomWorkspace {
    pub(crate) fn new(
        paths: DataPaths,
        settings: Settings,
        history: HistoryService,
    ) -> std::io::Result<Self> {
        let (commands, requests) = mpsc::sync_channel(16);
        let (sender, events) = mpsc::sync_channel(64);
        let (contact_sender, contact_events) = mpsc::sync_channel(64);
        let stopping = Arc::new(AtomicBool::new(false));
        let output = Output {
            sender,
            stopping: stopping.clone(),
        };
        let contact_output = Output {
            sender: contact_sender,
            stopping: stopping.clone(),
        };
        let worker = thread::Builder::new()
            .name("campfire-room-workspace".into())
            .spawn(move || {
                crate::localization::select(&settings.interface_language);
                let contacts = start_contacts(&paths.settings, &settings);
                Controller {
                    output,
                    contact_output,
                    paths,
                    settings,
                    contacts,
                    contact_address: None,
                    contact_profile_pending: false,
                    drafts_need_write: false,
                    history,
                    room: None,
                }
                .run(requests);
            })?;
        Ok(Self {
            commands,
            events,
            contact_events,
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

    fn save_drafts(
        &mut self,
        room_id: String,
        drafts: RoomDraftSnapshot,
    ) -> Result<(), QueueUnavailable> {
        self.queue(Intent::SaveDrafts { room_id, drafts })
    }

    fn send(
        &mut self,
        channel: TextChannel,
        text: String,
        reply_to: Option<MessageTarget>,
    ) -> Result<(), RoomError> {
        self.queue(Intent::Send(channel, text, reply_to))
            .map_err(RoomError::Queue)
    }

    fn chat_action(&mut self, action: ChatAction) -> Result<(), ChatActionError> {
        self.queue(Intent::ChatAction(action))
            .map_err(ChatActionError::Queue)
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

struct Output<Event> {
    sender: SyncSender<Event>,
    stopping: Arc<AtomicBool>,
}

impl<Event> Output<Event> {
    fn stopping(&self) -> bool {
        self.stopping.load(Ordering::Relaxed)
    }

    fn send(&self, mut event: Event) {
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
    output: Output<RoomEvent>,
    contact_output: Output<contact_workspace::Event>,
    paths: DataPaths,
    settings: Settings,
    contacts: ContactsConnection,
    contact_address: Option<iroh::EndpointAddr>,
    contact_profile_pending: bool,
    drafts_need_write: bool,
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
    message_changes: chat_actions::Changes,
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
        self.send_contacts_snapshot();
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
                Ok(Intent::SaveDrafts { room_id, drafts }) => {
                    self.remember_drafts(room_id, drafts);
                    self.persist_drafts();
                }
                Ok(Intent::Send(channel, text, reply_to)) => {
                    let event = match self.send(channel, text, reply_to) {
                        Ok(()) => RoomEvent::SendAccepted,
                        Err(error) => RoomEvent::SendFailed(error),
                    };
                    self.output.send(event);
                }
                Ok(Intent::ChatAction(action)) => self.apply_chat_action(action),
                Ok(Intent::Voice(request)) => self.apply_voice(request),
                Ok(Intent::Contact(request)) => self.contact_request(request),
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
        // Native close may follow immediately after accepting a draft snapshot.
        // Drain those snapshots before releasing ownership of the profile.
        for request in requests.try_iter() {
            if let Intent::SaveDrafts { room_id, drafts } = request {
                self.remember_drafts(room_id, drafts);
            }
        }
        self.persist_drafts();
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
            message_changes: chat_actions::Changes::default(),
            voice: WorkspaceVoice::default(),
            published_voice: None,
            room_name_pending: false,
        });
        self.output
            .send(RoomEvent::Status(tr!(connecting_to_room).into()));
        Ok(())
    }

    fn remember_drafts(&mut self, room_id: String, drafts: RoomDraftSnapshot) {
        let previous_channel = self
            .settings
            .selected_text_channels
            .get(&room_id)
            .copied()
            .unwrap_or_default();
        let selected = drafts.selected;
        self.drafts_need_write |= self.settings.drafts.remember_room(&room_id, drafts);
        if selected != previous_channel {
            self.settings
                .selected_text_channels
                .insert(room_id, selected);
            self.drafts_need_write = true;
        }
    }

    fn persist_drafts(&mut self) {
        if !self.drafts_need_write {
            return;
        }
        match profile_settings::save(&self.paths.settings, &self.settings) {
            Ok(()) => self.drafts_need_write = false,
            Err(error) => {
                eprintln!("chat drafts: {error:#}");
                self.output
                    .send(RoomEvent::Status(tr!(could_not_save_settings).into()));
            }
        }
    }

    fn send(
        &self,
        channel: TextChannel,
        mut text: String,
        reply_to: Option<MessageTarget>,
    ) -> Result<(), RoomError> {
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
        let reply_to = reply_to
            .map(|target| {
                let key = MessageKey::from_parts(&target.author_id, &target.message_id);
                let reference = ReplyReference::new(&target.author_id, &target.message_id);
                if session.index.row(&key).is_some_and(|row| !row.deleted) && reference.is_valid() {
                    Ok(reference)
                } else {
                    Err(RoomError::ReplyUnavailable)
                }
            })
            .transpose()?;
        session
            .connection
            .commands()
            .try_send(Command::Text {
                channel,
                text,
                media: None,
                reply_to,
            })
            .map_err(RoomError::Queue)
    }

    fn poll_contacts(&mut self) {
        if self.contact_profile_pending {
            self.contact_profile_pending = matches!(
                self.contacts.commands().try_send_with(&mut || {
                    contacts_actor::Command::Profile(self.settings.contact_profile())
                }),
                Err(QueueUnavailable::Full)
            );
        }
        for _ in 0..EVENTS_PER_TICK {
            match self.contacts.try_event() {
                Some(contacts_actor::Event::Ready(address)) => {
                    if let Some(session) = &self.room {
                        session.connection.publish_contact(address.clone());
                    }
                    self.contact_address = Some(address);
                }
                Some(contacts_actor::Event::Status(status)) => {
                    self.output.send(RoomEvent::Status(status))
                }
                Some(event) => self.forward_contact_event(event),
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
                let selected = self
                    .settings
                    .selected_text_channels
                    .get(&id)
                    .copied()
                    .unwrap_or_default();
                let drafts = self.settings.drafts.restore_room(&id, selected);
                self.output.send(RoomEvent::Opened {
                    room,
                    history,
                    drafts,
                });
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
            // Local changes are already saved before they are published.
            Event::MessageChanged { author, change } if author != session.own_id => {
                session.queue_change(author, change);
            }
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
    let deleted = message.is_deleted();
    let own = message.author == own_id;
    let editable = own && !deleted && !message.text.is_empty();
    let text = if deleted {
        tr!(message_deleted_2).into()
    } else if message.text.is_empty() {
        message.file_names()
    } else {
        message.text
    };
    RoomMessage {
        own,
        deleted,
        editable,
        reply_to: message.reply_to.map(|reference| {
            let (author, id) = reference.key();
            MessageTarget {
                author_id: author.into(),
                message_id: id.into(),
            }
        }),
        author_id: message.author,
        id: message.id,
        author: message.name,
        text,
        channel: message.channel,
    }
}
