//! Run room chat and voice behind the Application workspace port.

use super::{
    contacts as contacts_actor,
    room::{Command, Event, InvitationLifetime, Invite, Presence, RoomStorage},
};
use crate::{
    chat::{
        ChatMessage, MAX_CHAT_MESSAGE_BYTES, MessageKey, replies::ReplyReference,
        revisions::MessageChange,
    },
    history::{HistoryService, Index},
    profile_settings::{self, SavedRoom, Settings},
    storage::DataPaths,
};
use campfire_application::{
    calls as call_workspace,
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
        notice::{ConnectionCause, Notice, Operation},
    },
    session::{EventSignal, EventSource, IdentityStore, QueueUnavailable},
};

mod avatar_settings;
mod avatars;
mod call_layout;
mod calls;
mod chat_actions;
mod contacts;
mod event_signal;
mod files;
mod friends;
mod network_settings;
mod notifications;
mod profile_backup;
mod profile_preferences;
mod reactions;
mod retention;
pub(crate) mod screen_share;
#[cfg(test)]
mod tests;
mod voice;
use voice::WorkspaceVoice;
mod voice_preferences;
use campfire_infrastructure::{attachments::LocalAttachments, history::JsonHistory};
use campfire_networking::mode::EndpointMode;
use campfire_networking::session::{ContactsConnection, RoomConnection};
use event_signal::WorkspaceEventSignal;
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

struct NetworkStartup {
    mode: EndpointMode,
    identity_store: Arc<dyn IdentityStore>,
}

pub(crate) struct DesktopRoomWorkspace {
    input_level:
        tokio::sync::watch::Receiver<campfire_application::voice::settings::MicrophoneLevel>,
    focused_talk: tokio::sync::watch::Sender<
        Option<campfire_application::profile::preferences::TalkShortcut>,
    >,
    pub(crate) live_frames: crate::media::live_video::LiveFrames,
    commands: SyncSender<Intent>,
    events: Receiver<RoomEvent>,
    contact_events: Receiver<contact_workspace::Event>,
    event_signal: Arc<WorkspaceEventSignal>,
    preferences_save: Option<profile_preferences::Pending>,
    avatar_result: Option<avatar_settings::PendingResult>,
    profile_backup: profile_backup::Requests,
    voice_preferences: voice_preferences::Requests,
    sharing: screen_share::Requests,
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
    SetPeerVoiceGain(
        campfire_application::session::SessionId,
        campfire_application::voice::PeerGain,
    ),
    ScreenShare(
        campfire_application::session::SessionId,
        campfire_application::screen_share::Request,
    ),
    SharePreview(
        campfire_application::screen_share::Preview,
        SyncSender<
            Result<
                campfire_application::capture_catalog::PreviewFrame,
                campfire_application::screen_share::Error,
            >,
        >,
    ),
    CancelSharePreview,
    ShareAudioApplications(screen_share::ApplicationsCompletion),
    Call(call_workspace::Request),
    Contact(contact_workspace::Request),
    SavePreferences {
        edit: profile_preferences::Edit,
        complete: SyncSender<Result<(), SaveError>>,
    },
    CheckMicrophone {
        processing:
            tokio::sync::watch::Receiver<campfire_application::voice::settings::InputProcessing>,
        preferences: campfire_application::voice::settings::Preferences,
        status: tokio::sync::watch::Sender<campfire_application::voice::settings::MonitorState>,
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
        identity_store: Arc<dyn IdentityStore>,
    ) -> std::io::Result<Self> {
        let mode = settings.network_mode.into();
        Self::start_worker(
            paths,
            settings,
            history,
            attachment_files,
            retention_settings,
            local_avatar,
            NetworkStartup {
                mode,
                identity_store,
            },
        )
    }

    fn start_worker(
        paths: DataPaths,
        settings: Settings,
        history: HistoryService,
        attachment_files: LocalAttachments,
        retention_settings: Box<dyn RetentionSettings + Send>,
        local_avatar: Option<Avatar>,
        network: NetworkStartup,
    ) -> std::io::Result<Self> {
        let NetworkStartup {
            mode,
            identity_store,
        } = network;
        let (commands, requests) = mpsc::sync_channel(16);
        let (sender, events) = mpsc::sync_channel(64);
        let (contact_sender, contact_events) = mpsc::sync_channel(64);
        let stopping = Arc::new(AtomicBool::new(false));
        let event_signal = Arc::new(WorkspaceEventSignal::default());
        let output = Output {
            sender,
            stopping: stopping.clone(),
            event_signal: event_signal.clone(),
        };
        let contact_output = Output {
            sender: contact_sender,
            stopping: stopping.clone(),
            event_signal: event_signal.clone(),
        };
        let (publish_level, input_level) = tokio::sync::watch::channel(Default::default());
        let (focused_talk, held_talk) = tokio::sync::watch::channel(None);
        let live_frames = crate::media::live_video::LiveFrames::default();
        let playback_frames = live_frames.clone();
        let worker = thread::Builder::new()
            .name("campfire-room-workspace".into())
            .spawn(move || {
                crate::localization::select(&settings.interface_language);
                let retention = RetentionController::load(
                    retention_settings,
                    Instant::now(),
                    retention::emit(&output),
                );
                if settings.bypass_vpn {
                    super::vpn_bypass::configure(settings.vpn_adapter.as_ref());
                }
                let contacts = ContactsConnection::start(
                    paths.settings.clone(),
                    settings.contact_profile(),
                    settings.friends.clone(),
                    mode,
                    Arc::new(JsonHistory::new(paths.settings.join("DirectMessages"))),
                    identity_store.clone(),
                );
                Controller {
                    idle_voice: VoiceState::default(),
                    input_level: publish_level,
                    focused_talk: held_talk,
                    live_frames: playback_frames,
                    output,
                    contact_output,
                    paths,
                    settings,
                    local_avatar,
                    avatar_picker: None,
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
                    identity_store,
                    endpoint_mode: mode,
                    calls: calls::Calls::default(),
                    share_preview: None,
                    preview_decoder: None,
                    share_audio_applications: Default::default(),
                    room: None,
                }
                .run(requests);
            })?;
        Ok(Self {
            input_level,
            focused_talk,
            live_frames,
            commands,
            events,
            contact_events,
            event_signal,
            preferences_save: None,
            avatar_result: None,
            profile_backup: Default::default(),
            voice_preferences: Default::default(),
            sharing: Default::default(),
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
    fn focused_talk(&self, held: Option<campfire_application::profile::preferences::TalkShortcut>) {
        self.focused_talk.send_replace(held);
    }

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

    fn set_peer_voice_gain(
        &mut self,
        session: campfire_application::session::SessionId,
        gain: campfire_application::voice::PeerGain,
    ) -> Result<(), QueueUnavailable> {
        self.queue(Intent::SetPeerVoiceGain(session, gain))
    }

    fn call(&mut self, request: call_workspace::Request) -> Result<(), QueueUnavailable> {
        self.queue(Intent::Call(request))
    }

    fn react(&mut self, request: ReactionRequest) -> Result<(), ReactionError> {
        self.queue(Intent::Reaction(request))
            .map_err(ReactionError::Queue)
    }

    fn poll(&mut self) -> Option<RoomEvent> {
        self.events.try_recv().ok()
    }

    fn event_signal(&self) -> Arc<dyn EventSignal> {
        self.event_signal.clone()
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
    event_signal: Arc<WorkspaceEventSignal>,
}

impl<Event> Output<Event> {
    fn stopping(&self) -> bool {
        self.stopping.load(Ordering::Relaxed)
    }

    fn send(&self, mut event: Event) {
        while !self.stopping() {
            match self.sender.try_send(event) {
                Ok(()) => {
                    self.event_signal.event_queued();
                    return;
                }
                Err(TrySendError::Disconnected(_)) => return,
                Err(TrySendError::Full(waiting)) => {
                    event = waiting;
                    thread::sleep(Duration::from_millis(2));
                }
            }
        }
    }
}

struct Controller {
    idle_voice: VoiceState,
    input_level: tokio::sync::watch::Sender<campfire_application::voice::settings::MicrophoneLevel>,
    focused_talk: tokio::sync::watch::Receiver<
        Option<campfire_application::profile::preferences::TalkShortcut>,
    >,
    live_frames: crate::media::live_video::LiveFrames,
    output: Output<RoomEvent>,
    contact_output: Output<contact_workspace::Event>,
    paths: DataPaths,
    settings: Settings,
    local_avatar: Option<Avatar>,
    avatar_picker: Option<avatar_settings::Picker>,
    notification_audio: Option<notifications::Playing>,
    last_ringtone: Option<std::time::Instant>,
    retention: RetentionController,
    contacts: ContactsConnection,
    contact_address: Option<campfire_networking::identity::EndpointAddr>,
    contact_profile_pending: bool,
    contact_list_pending: bool,
    drafts_need_write: bool,
    file_jobs: files::FileJobs,
    history: HistoryService,
    attachment_files: LocalAttachments,
    identity_store: Arc<dyn IdentityStore>,
    endpoint_mode: EndpointMode,
    share_preview: Option<screen_share::PreviewJob>,
    preview_decoder: Option<JoinHandle<()>>,
    share_audio_applications: screen_share::Applications,
    calls: calls::Calls,
    room: Option<Session>,
}

struct Session {
    connection: RoomConnection,
    name: Option<String>,
    private_call: bool,
    invite: Option<Invite>,
    mapping_pending: bool,
    room: Option<RoomInfo>,
    terminal_failure: Option<ConnectionCause>,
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
    sharing: screen_share::Session,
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
        let mut monitor: Option<voice_preferences::LocalMonitor> = None;
        while !self.output.stopping() {
            let timeout = if self
                .room
                .as_ref()
                .is_some_and(|room| room.sharing.is_watching())
            {
                Duration::from_millis(8)
            } else if self.room.is_some() {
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
                    self.cancel_calls();
                    self.cancel_share_preview();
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
                Ok(Intent::Voice(request)) => {
                    if matches!(
                        request,
                        VoiceRequest::ToggleMuted | VoiceRequest::ToggleDeafened
                    ) {
                        monitor = None;
                    }
                    self.apply_voice(request);
                }
                Ok(Intent::SetPeerVoiceGain(session, gain)) => {
                    let result = self.save_peer_voice_gain(session, gain);
                    self.output
                        .send(RoomEvent::PeerVoiceGain { session, result });
                }
                Ok(Intent::ScreenShare(session, request)) => {
                    self.apply_screen_share(session, request)
                }
                Ok(Intent::SharePreview(preview, complete)) => {
                    self.request_share_preview(preview, complete)
                }
                Ok(Intent::CancelSharePreview) => self.cancel_share_preview(),
                Ok(Intent::ShareAudioApplications(complete)) => {
                    self.share_audio_applications.refresh(complete)
                }
                Ok(Intent::Call(request)) => self.apply_call(request),
                Ok(Intent::Contact(request)) => self.contact_request(request),
                Ok(Intent::SavePreferences { edit, complete }) => {
                    let _ = complete.try_send(self.save_profile_edit(edit));
                }
                Ok(Intent::CheckMicrophone {
                    preferences,
                    processing,
                    status,
                }) => {
                    monitor.take();
                    if self.in_voice() {
                        status.send_replace(
                            campfire_application::voice::settings::MonitorState::MicrophoneInCall,
                        );
                    } else {
                        monitor =
                            voice_preferences::LocalMonitor::start(preferences, processing, status);
                    }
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
            let level = self
                .room
                .as_ref()
                .map(|room| room.voice.level)
                .unwrap_or_default();
            self.input_level.send_if_modified(|last| {
                if *last == level {
                    return false;
                }
                *last = level;
                true
            });
            self.poll_calls();
            self.poll_file_jobs();
            self.poll_avatar_picker();
            self.poll_share_preview();
            self.share_audio_applications.poll();
            if monitor
                .as_mut()
                .is_some_and(|check| !check.poll(self.in_voice()))
            {
                monitor.take();
            }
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
        self.cancel_calls();
        self.room.take();
        let _ = self.contacts.stop_and_wait();
    }

    fn open(&mut self, request: RoomRequest) -> Result<(), RoomError> {
        let parse_invite = |code: &str| -> Result<Invite, RoomError> {
            let invitation = Invite::parse(code).map_err(RoomError::InvalidInvitation)?;
            if invitation.is_private_call() {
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
        self.cancel_calls();
        self.open_session(invite, name, None);
        Ok(())
    }

    fn open_session(
        &mut self,
        invite: Option<Invite>,
        name: Option<String>,
        members: Option<std::collections::BTreeSet<campfire_networking::identity::EndpointId>>,
    ) {
        self.prepare_retention_room_transition();
        self.cancel_share_preview();
        self.room.take();
        let private_call =
            members.is_some() || invite.as_ref().is_some_and(Invite::is_private_call);
        let room_id = invite.as_ref().map(Invite::room_id);
        let connection = self.contacts.open_room(
            self.paths.settings.clone(),
            self.settings.room_display_name(room_id.as_deref()),
            invite,
            self.endpoint_mode,
            members,
            RoomStorage {
                history: Some(self.history.clone()),
                attachments: self.attachment_files.clone(),
                identity_store: self.identity_store.clone(),
            },
        );
        self.room = Some(Session {
            connection,
            name,
            private_call,
            invite: None,
            mapping_pending: false,
            room: None,
            terminal_failure: None,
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
            voice: WorkspaceVoice::with_idle_state(self.idle_voice),
            sharing: screen_share::Session::new(self.live_frames.clone()),
            published_voice: None,
            room_name_pending: false,
        });
        self.send_management_snapshot();
        self.output.send(RoomEvent::Status(Notice::Connecting));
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
                    .send(RoomEvent::Status(Notice::SettingsSaveFailed));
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

    fn in_voice(&self) -> bool {
        self.room
            .as_ref()
            .is_some_and(|session| session.voice.state().channel.is_some())
    }

    fn apply_voice(&mut self, request: VoiceRequest) {
        if matches!(request, VoiceRequest::Join(_)) {
            self.notification_audio = None;
        }
        let Some(session) = self.room.as_mut().filter(|session| session.room.is_some()) else {
            match request {
                VoiceRequest::ToggleMuted => self.idle_voice.muted = !self.idle_voice.muted,
                VoiceRequest::ToggleDeafened => {
                    self.idle_voice.deafened = !self.idle_voice.deafened
                }
                _ => {
                    self.output.send(RoomEvent::VoiceFailed {
                        error: RoomError::NotConnected,
                        state: self.idle_voice,
                    });
                    return;
                }
            }
            if let Some(opening) = &mut self.room {
                opening.voice = WorkspaceVoice::with_idle_state(self.idle_voice);
            }
            self.output.send(RoomEvent::VoiceChanged(self.idle_voice));
            return;
        };
        let result = session
            .voice
            .apply(request, &session.connection, &self.settings)
            .map_err(RoomError::Voice);
        session.publish_presence(&self.settings);
        let state = session.voice.state();
        self.idle_voice = VoiceState {
            channel: None,
            ..state
        };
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
        if room.private_call {
            return;
        }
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
                .send(RoomEvent::Status(Notice::SettingsSaveFailed));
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
                    let error = session
                        .terminal_failure
                        .take()
                        .map_or(RoomError::Disconnected, RoomError::ConnectionFailed);
                    self.cancel_calls();
                    self.cancel_share_preview();
                    self.room.take();
                    self.send_management_snapshot();
                    self.output.send(RoomEvent::Closed(error));
                    return;
                }
            };
            match event {
                Event::AccessRevoked => {
                    self.cancel_calls();
                    self.cancel_share_preview();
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
            if let Some(error) = session.voice.poll(
                &self.settings,
                *self.focused_talk.borrow() == Some(self.settings.talk_shortcut),
            ) {
                eprintln!("voice stream: {error}");
                self.output.send(RoomEvent::VoiceFailed {
                    state: session.voice.state(),
                    error: RoomError::Voice(campfire_application::room::VoiceError::Stream),
                });
            }
            let identity = session.connection.identity();
            session.sharing.poll(
                &session.connection,
                &session.members,
                &mut session.voice,
                &session.own_id,
                &self.settings,
                |event| {
                    self.output.send(RoomEvent::ScreenShare {
                        session: identity,
                        event,
                    });
                },
            );
            if let Some(preferences) = session.sharing.take_applied_preferences()
                && let Err(error) = screen_share::remember_preferences(
                    &mut self.settings,
                    &self.paths.settings,
                    preferences,
                )
            {
                self.output.send(RoomEvent::ScreenShare {
                    session: identity,
                    event: campfire_application::screen_share::Event::Failed(error),
                });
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
                let can_manage_shared_pins =
                    !session.private_call && invite.host.id.to_string() == session.own_id;
                session.publish_invitation =
                    can_manage_shared_pins && !invite.validity.automatic_admission();
                let save = if session.private_call {
                    RememberedInvitation {
                        code: None,
                        error: None,
                    }
                } else {
                    remember_invitation(&self.paths, &mut self.settings, &invite)
                };
                session.invite = Some(invite.clone());
                let room = RoomInfo {
                    id: id.clone(),
                    session_id: session.connection.identity(),
                    can_manage_shared_pins,
                    private_call: session.private_call,
                    call_layout: self
                        .settings
                        .call_layouts
                        .get(&id)
                        .filter(|_| !session.private_call)
                        .cloned()
                        .unwrap_or_default(),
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
                    Some(Err(error)) => {
                        eprintln!("room history: {error:#}");
                        (Default::default(), Some(Notice::HistoryReadFailed))
                    }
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
                if session.private_call {
                    return;
                }
                let Some(room) = session
                    .room
                    .as_mut()
                    .filter(|room| room.id == invite.room_id())
                else {
                    return;
                };
                invite.name.clone_from(&room.title);
                session.invite = Some(invite.clone());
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
            Event::Members(members) => {
                self.update_friend_members(members);
                self.call_members_changed();
            }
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
            Event::Ring {
                peer,
                name,
                call_id,
                channel,
            } => self.receive_call(
                campfire_domain::calls::CallTarget::RoomPeer(peer),
                name,
                call_id,
                None,
                channel,
            ),
            Event::OutgoingRoomCall { call_id, targets } => {
                self.room_call_delivered(call_id, targets)
            }
            Event::CallAnswered { peer, signal } => self.call_answered(
                campfire_domain::calls::CallTarget::RoomPeer(peer),
                Some(signal),
                false,
            ),
            Event::RouterMapping(status) => {
                session.mapping_pending = matches!(status, super::room::PortMappingStatus::Pending)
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
                if let Notice::Connection(Operation::Room, cause) = &status {
                    session.terminal_failure = Some(cause.clone());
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
        let capture = self.sharing.presence();
        let named_room = self.room.as_ref().filter(|_| self.room_name_pending);
        if named_room.is_none()
            && capture == self.sharing.advertised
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
                let mut presence = Presence::profile_update(
                    profile,
                    named_room.map(|room| settings.room_display_name(Some(&room.id))),
                    state.muted,
                    state.deafened,
                    speaking,
                );
                presence.sharing = capture.0;
                presence.system_audio = capture.1;
                Command::Presence(presence)
            })
            .is_ok()
        {
            self.published_voice = Some(advertised);
            self.sharing.advertised = capture;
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
    error: Option<Notice>,
}

fn remember_invitation(
    paths: &DataPaths,
    settings: &mut Settings,
    invite: &Invite,
) -> RememberedInvitation {
    let code = match invite.encode() {
        Ok(code) => code,
        Err(error) => {
            eprintln!("room invitation encoding: {error:#}");
            return RememberedInvitation {
                code: None,
                error: Some(Notice::InvitationEncodeFailed),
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
        .map(|error| {
            eprintln!("save room invitation: {error:#}");
            Notice::SettingsSaveFailed
        });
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
        text: if deleted { String::new() } else { message.text },
        media: message.media.as_ref().map(Into::into),
        timestamp: message.timestamp,
        channel: message.channel,
    }
}
