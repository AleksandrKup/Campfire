//! Run room chat and voice behind the Application workspace port.

use super::{
    contacts as contacts_actor,
    desktop::{ContactsConnection, RoomConnection, start_contacts},
    room::{Command, Event, InvitationLifetime, Invite, Presence, RoomStorage},
};
use crate::{
    chat::{
        ChatMessage, MAX_CHAT_MESSAGE_BYTES, MessageKey, replies::ReplyReference,
        revisions::MessageChange,
    },
    history::{HistoryService, Index},
    localization::tr,
    profile_settings::{self, SavedRoom, Settings},
    storage::DataPaths,
};
use campfire_application::{
    chat::drafts::RoomDraftSnapshot,
    chat::room_actions::{ChatAction, ChatActionError, ChatActionResult, MessageTarget, PinScope},
    chat::room_files::{FileError, FileRequest},
    chat::room_reactions::{ReactionError, ReactionRequest, ReactionSummary},
    contacts as contact_workspace,
    history::{RetentionSettings, retention::Controller as RetentionController},
    profile::{Avatar, SaveError},
    room::{
        RoomError, RoomEvent, RoomInfo, RoomMessage, RoomRequest, RoomWorkspace, TextChannel,
        VoiceChannel, VoiceRequest, VoiceState,
    },
    session::{EventSource, QueueUnavailable},
};

mod avatar_settings;
mod avatars;
mod chat_actions;
mod contacts;
mod files;
mod friends;
mod network_settings;
mod notifications;
mod profile_backup;
mod profile_preferences;
mod reactions;
mod retention;
mod voice;
use voice::WorkspaceVoice;
mod voice_preferences;
use campfire_infrastructure::attachments::LocalAttachments;
pub(crate) use network_settings::read as read_network_preferences;
pub(crate) use notifications::read as read_notification_preferences;
pub(crate) use profile_preferences::{interface_preferences, status_preferences};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, SyncSender, TryRecvError, TrySendError},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
pub(crate) use voice_preferences::read as read_voice_preferences;

const POLL_INTERVAL: Duration = Duration::from_millis(20);
const EVENTS_PER_TICK: usize = 24;

pub(crate) struct DesktopRoomWorkspace {
    commands: SyncSender<Intent>,
    events: Receiver<RoomEvent>,
    contact_events: Receiver<contact_workspace::Event>,
    preferences_save: Option<profile_preferences::Pending>,
    avatar_result: Option<avatar_settings::PendingResult>,
    profile_backup: profile_backup::Requests,
    voice_preferences: voice_preferences::Requests,
    stopping: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

enum Intent {
    Avatar {
        request: campfire_application::profile::avatar_settings::Request,
        complete: avatar_settings::Completion,
    },
    ProfileBackup(profile_backup::Command),
    Retention(campfire_application::history::retention::Request),
    NetworkSettings(campfire_application::network_settings::Request),
    Notifications(campfire_application::notifications::Request),
    Open(RoomRequest),
    Leave,
    SaveDrafts {
        room_id: String,
        drafts: RoomDraftSnapshot,
    },
    Send(TextChannel, String, Option<MessageTarget>),
    ChatAction(ChatAction),
    Reaction(ReactionRequest),
    Files(FileRequest),
    Voice(VoiceRequest),
    Contact(contact_workspace::Request),
    SavePreferences {
        edit: profile_preferences::Edit,
        complete: SyncSender<Result<(), SaveError>>,
    },
    SaveVoicePreferences {
        preferences: campfire_application::voice::settings::Preferences,
        complete: SyncSender<Result<(), campfire_application::voice::settings::SaveError>>,
    },
}

impl DesktopRoomWorkspace {
    pub(crate) fn new(
        paths: DataPaths,
        settings: Settings,
        history: HistoryService,
        attachment_files: LocalAttachments,
        retention_settings: Box<dyn RetentionSettings + Send>,
        local_avatar: Option<Avatar>,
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
                let retention = RetentionController::load(
                    retention_settings,
                    Instant::now(),
                    retention::emit(&output),
                );
                let active_vpn_adapter = settings
                    .bypass_vpn
                    .then(|| {
                        settings
                            .vpn_adapter
                            .as_ref()
                            .map(|adapter| adapter.name.clone())
                    })
                    .flatten();
                let contacts = start_contacts(&paths.settings, &settings);
                Controller {
                    output,
                    contact_output,
                    paths,
                    settings,
                    local_avatar,
                    avatar_picker: None,
                    active_vpn_adapter,
                    notification_audio: None,
                    last_ringtone: None,
                    retention,
                    contacts,
                    contact_address: None,
                    contact_profile_pending: false,
                    contact_list_pending: false,
                    drafts_need_write: false,
                    file_jobs: files::FileJobs::default(),
                    history,
                    attachment_files,
                    room: None,
                }
                .run(requests);
            })?;
        Ok(Self {
            commands,
            events,
            contact_events,
            preferences_save: None,
            avatar_result: None,
            profile_backup: Default::default(),
            voice_preferences: Default::default(),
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

    fn files(&mut self, request: FileRequest) -> Result<(), FileError> {
        self.queue(Intent::Files(request)).map_err(FileError::Queue)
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

    fn react(&mut self, request: ReactionRequest) -> Result<(), ReactionError> {
        self.queue(Intent::Reaction(request))
            .map_err(ReactionError::Queue)
    }

    fn poll(&mut self) -> Option<RoomEvent> {
        self.events.try_recv().ok()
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
    local_avatar: Option<Avatar>,
    avatar_picker: Option<avatar_settings::Picker>,
    active_vpn_adapter: Option<String>,
    notification_audio: Option<notifications::Playing>,
    last_ringtone: Option<std::time::Instant>,
    retention: RetentionController,
    contacts: ContactsConnection,
    contact_address: Option<iroh::EndpointAddr>,
    contact_profile_pending: bool,
    contact_list_pending: bool,
    drafts_need_write: bool,
    file_jobs: files::FileJobs,
    history: HistoryService,
    attachment_files: LocalAttachments,
    room: Option<Session>,
}

struct Session {
    connection: RoomConnection,
    name: Option<String>,
    room: Option<RoomInfo>,
    opening_status: Option<String>,
    own_id: String,
    members: Vec<super::room::Member>,
    avatars: avatars::RemoteAvatars,
    publish_avatar: bool,
    friend_deliveries: std::collections::HashMap<String, std::time::Instant>,
    index: Index,
    publish_invitation: bool,
    transfers: files::Transfers,
    shared_pins: Vec<MessageKey>,
    message_changes: chat_actions::Changes,
    reactions: crate::chat::reactions::ReactionState,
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
        self.send_management_snapshot();
        self.publish_retention();
        while !self.output.stopping() {
            let timeout = if self.room.is_some() {
                POLL_INTERVAL
            } else {
                Duration::from_millis(100)
            };
            match requests.recv_timeout(timeout) {
                Ok(Intent::Avatar { request, complete }) => {
                    self.apply_avatar_request(request, complete)
                }
                Ok(Intent::ProfileBackup(command)) => self.apply_profile_backup(command),
                Ok(Intent::Retention(request)) => self.apply_retention(request),
                Ok(Intent::NetworkSettings(request)) => self.apply_network_settings(request),
                Ok(Intent::Notifications(request)) => self.apply_notifications(request),
                Ok(Intent::Open(request)) => {
                    if let Err(error) = self.open(request) {
                        self.output.send(RoomEvent::OpenFailed(error));
                    }
                }
                Ok(Intent::Leave) => {
                    self.room.take();
                    self.send_management_snapshot();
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
                Ok(Intent::Reaction(request)) => self.react(request),
                Ok(Intent::Files(request)) => self.apply_file_request(request),
                Ok(Intent::Voice(request)) => self.apply_voice(request),
                Ok(Intent::Contact(request)) => self.contact_request(request),
                Ok(Intent::SavePreferences { edit, complete }) => {
                    let _ = complete.try_send(self.save_profile_edit(edit));
                }
                Ok(Intent::SaveVoicePreferences {
                    preferences,
                    complete,
                }) => {
                    let _ = complete.try_send(self.save_voice_preferences(preferences));
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
            self.poll_contacts();
            self.poll_room();
            self.poll_file_jobs();
            self.poll_avatar_picker();
            self.poll_attention_sound();
            self.poll_retention();
        }
        // Native close may follow immediately after accepting a draft snapshot.
        // Drain those snapshots before releasing ownership of the profile.
        for request in requests.try_iter() {
            if let Intent::SaveDrafts { room_id, drafts } = request {
                self.remember_drafts(room_id, drafts);
            }
        }
        self.persist_drafts();
        self.stop_retention();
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
        self.prepare_retention_room_transition();
        self.room.take();
        let room_id = invite.as_ref().map(Invite::room_id);
        let connection = self.contacts.open_room(
            self.paths.settings.clone(),
            self.settings.room_display_name(room_id.as_deref()),
            invite,
            self.settings.network_mode,
            None,
            RoomStorage {
                history: Some(self.history.clone()),
                attachments: self.attachment_files.clone(),
            },
        );
        self.room = Some(Session {
            connection,
            name,
            room: None,
            opening_status: None,
            own_id: String::new(),
            members: Vec::new(),
            avatars: avatars::RemoteAvatars::default(),
            publish_avatar: self.settings.avatar.is_some(),
            friend_deliveries: Default::default(),
            index: Default::default(),
            publish_invitation: false,
            transfers: files::Transfers::default(),
            shared_pins: Vec::new(),
            message_changes: chat_actions::Changes::default(),
            reactions: crate::chat::reactions::ReactionState::default(),
            voice: WorkspaceVoice::default(),
            published_voice: None,
            room_name_pending: false,
        });
        self.send_management_snapshot();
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
        self.publish_pending_friends();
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
                    self.send_management_snapshot();
                }
                Some(contacts_actor::Event::Status(status)) => {
                    self.output.send(RoomEvent::Status(status))
                }
                Some(event) => self.forward_contact_event(event),
                None => break,
            }
        }
    }

    fn apply_voice(&mut self, request: VoiceRequest) {
        if matches!(request, VoiceRequest::Join(_)) {
            self.notification_audio = None;
        }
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
                    self.send_management_snapshot();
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
                    self.send_management_snapshot();
                    self.output
                        .send(RoomEvent::Closed(RoomError::AccessRevoked));
                    return;
                }
                event => self.apply_event(event),
            }
        }
        self.poll_friend_requests();
        if let Some(session) = &mut self.room {
            session.flush_admissions();
            session.flush_avatars(&self.settings);
            if let Some(error) = session.voice.poll(&self.settings) {
                self.output.send(RoomEvent::Status(error));
            }
            session.publish_presence(&self.settings);
            session.poll_changes(&self.history, &self.output);
            session.transfers.poll(&self.output);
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
                let can_manage_shared_pins = invite.host.id.to_string() == session.own_id;
                session.publish_invitation =
                    can_manage_shared_pins && !invite.validity.automatic_admission;
                let save = remember_invitation(&self.paths, &mut self.settings, &invite);
                let room = RoomInfo {
                    id: id.clone(),
                    session_id: session.connection.identity(),
                    can_manage_shared_pins,
                    title: invite.name,
                    invitation: if session.publish_invitation {
                        None
                    } else {
                        save.code
                    },
                };
                let snapshot = session.connection.take_initial_history(&id);
                let (records, history_error) = match snapshot {
                    Some(Ok(startup)) => {
                        session.index = startup.index;
                        (startup.recent, None)
                    }
                    Some(Err(error)) => (Default::default(), Some(error.to_string())),
                    None => (Default::default(), None),
                };
                let reaction_notice = session.load_reactions(&self.history, &id);
                let history = records
                    .into_iter()
                    .flatten()
                    .map(|record| session.message_view(record.message))
                    .collect();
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
                if let Some(notice) = reaction_notice {
                    self.output.send(notice);
                }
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
            Event::FileOfferFinished { success } => {
                session.transfers.offer_finished(success, &self.output)
            }
            Event::DownloadStarted { id, progress } => session.transfers.started(&id, progress),
            Event::FileSaved { id, .. } => session.transfers.saved(&id, &self.output),
            Event::FileVerified { id, result } => {
                session
                    .transfers
                    .verified(&id, result.is_ok(), &self.output)
            }
            Event::SharedPins(mut pins) => {
                pins.retain(|pin| pin.pinned);
                pins.sort_unstable_by(|left, right| {
                    right
                        .issued_at
                        .cmp(&left.issued_at)
                        .then_with(|| left.key.cmp(&right.key))
                });
                session.shared_pins = pins.into_iter().map(|pin| pin.key).collect();
                self.output.send(RoomEvent::SharedPins(
                    session
                        .shared_pins
                        .iter()
                        .map(chat_actions::target)
                        .collect(),
                ));
            }
            Event::SharedPinApplied {
                key,
                pinned,
                success,
            } => {
                let result = if success {
                    Ok(ChatActionResult::PinChanged {
                        scope: PinScope::Shared,
                        target: chat_actions::target(&key),
                        pinned,
                    })
                } else {
                    Err(ChatActionError::Persist)
                };
                self.output.send(RoomEvent::ChatAction(result));
            }
            Event::Members(members) => self.update_friend_members(members),
            Event::Avatar { peer, avatar } => {
                if session.avatars.receive(&peer, avatar) {
                    self.send_room_participants();
                }
            }
            Event::FriendRequest { peer, profile } => self.receive_friend_request(peer, profile),
            Event::FriendAccepted {
                peer,
                request_token,
                profile,
            } => {
                self.receive_friend_acceptance(&peer, &request_token, profile);
            }
            Event::FriendDeclined {
                peer,
                request_token,
            } => self.receive_friend_decision(&peer, &request_token, false),
            Event::FriendCancelled {
                peer,
                request_token,
            } => self.receive_friend_decision(&peer, &request_token, true),
            Event::FriendDecisionAck {
                peer,
                request_token,
            } => self.receive_friend_ack(&peer, &request_token),
            Event::Ring { peer, name, .. } if !self.settings.blocks_room_peer(&peer) => {
                self.notify_incoming_call(&name);
            }
            Event::Message(message) => {
                let target = MessageKey::from(&message);
                let location = session.connection.take_history_location(&target);
                let received_at = location.map_or_else(crate::clock::timestamp, |(_, at)| at);
                if session.index.add(
                    &message,
                    location.and_then(|(offset, _)| offset),
                    received_at,
                ) {
                    let attention =
                        notifications::message_attention(&self.settings, &session.own_id, &message);
                    self.output
                        .send(RoomEvent::Message(session.message_view(message)));
                    if let Some(attention) = attention {
                        self.output.send(RoomEvent::Attention(attention));
                    }
                    session.apply_pending_reactions(&self.history, &self.output, &target);
                } else if let Ok(Some(change)) = MessageChange::from_snapshot(&message) {
                    session.queue_change(message.author, change);
                }
            }
            Event::Reaction { actor, change } => {
                session.receive_reaction(&self.history, &self.output, actor, change);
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

fn message_view(message: ChatMessage, own_id: &str, reactions: ReactionSummary) -> RoomMessage {
    let deleted = message.is_deleted();
    let own = message.author == own_id;
    let editable = own && !deleted && !message.text.is_empty();
    let attachments = if deleted {
        Vec::new()
    } else {
        message.files().map(files::file_info).collect()
    };
    let text = if deleted {
        tr!(message_deleted_2).into()
    } else if message.text.is_empty() && attachments.is_empty() {
        message.file_names()
    } else {
        message.text
    };
    RoomMessage {
        own,
        deleted,
        editable,
        attachments,
        reply_to: message.reply_to.map(|reference| {
            let (author, id) = reference.key();
            MessageTarget {
                author_id: author.into(),
                message_id: id.into(),
            }
        }),
        author_id: message.author,
        reactions,
        id: message.id,
        author: message.name,
        text,
        timestamp: message.timestamp,
        channel: message.channel,
    }
}
