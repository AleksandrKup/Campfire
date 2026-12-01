//! Run room chat and voice behind the Application workspace port.
use crate::platform::{DesktopUi, Media};

use crate::{
    chat::{
        ChatMessage, MAX_CHAT_MESSAGE_BYTES, MessageKey, replies::ReplyReference,
        revisions::MessageChange,
    },
    profile_settings::{self, SavedRoom, Settings},
    storage::DataPaths,
};
use campfire_application::{
    calls as call_workspace,
    chat::drafts::RoomDraftSnapshot,
    chat::media::ChatMedia,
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
use campfire_networking::{
    contacts as contacts_actor,
    history::{HistoryService, Index},
    room::{Command, Event, InvitationLifetime, Invite, Presence, RoomStorage},
};

mod avatar_settings;
mod avatars;
mod call_layout;
mod calls;
mod chat_actions;
mod contacts;
mod diagnostics;
mod files;
mod friend_online;
mod friends;
mod library;
mod management;
pub use library::preferences as read_library_preferences;
mod network_settings;
mod notifications;
mod pending_admission;
mod profile_backup;
mod profile_preferences;
mod quality;
mod reactions;
mod retention;
pub mod screen_share;
#[cfg(feature = "test-support")]
mod tests;
mod timeline;
mod unread;
pub use unread::saved as read_unread_rooms;
mod updates;
mod voice;
use voice::WorkspaceVoice;
mod voice_preferences;
mod window_geometry;
use crate::worker::{Output, Worker};
use campfire_infrastructure::{attachments::LocalAttachments, history::JsonHistory};
use campfire_networking::mode::EndpointMode;
use campfire_networking::session::{ContactsConnection, RoomConnection};
pub use network_settings::read as read_network_preferences;
pub use notifications::read as read_notification_preferences;
pub use profile_preferences::{
    game_activity_preferences, interface_preferences, status_preferences,
};
use std::{
    sync::{
        Arc,
        mpsc::{self, Receiver, SyncSender, TryRecvError},
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};
pub use voice_preferences::read as read_voice_preferences;
pub use window_geometry::read as read_window_geometry;

const POLL_INTERVAL: Duration = Duration::from_millis(20);
const EVENTS_PER_TICK: usize = 24;

#[derive(Clone)]
pub struct Platform {
    pub media: Arc<dyn Media>,
    pub ui: Arc<dyn DesktopUi>,
    pub copy: Arc<dyn campfire_application::session::DesktopCopy>,
}

/// Resources owned by one workspace for the duration of the desktop session.
pub struct Setup {
    pub application_version: &'static str,
    pub paths: DataPaths,
    pub settings: Settings,
    pub history: HistoryService,
    pub attachment_files: LocalAttachments,
    pub retention_settings: Box<dyn RetentionSettings + Send>,
    pub local_avatar: Option<Avatar>,
    pub identity_store: Arc<dyn IdentityStore>,
    pub platform: Platform,
    pub updater: Option<Arc<dyn campfire_application::updates::Backend>>,
}

pub struct DesktopRoomWorkspace {
    worker: Worker<Intent>,
    input_level:
        tokio::sync::watch::Receiver<campfire_application::voice::settings::MicrophoneLevel>,
    focused_talk: tokio::sync::watch::Sender<
        Option<campfire_application::profile::preferences::TalkShortcut>,
    >,
    media: Arc<dyn Media>,
    window_geometry: tokio::sync::watch::Sender<
        Option<campfire_application::desktop::window_geometry::Geometry>,
    >,
    preferences_save: Option<profile_preferences::Pending>,
    avatar_result: Option<avatar_settings::PendingResult>,
    profile_backup: profile_backup::Requests,
    voice_preferences: voice_preferences::Requests,
    sharing: screen_share::Requests,
}

enum Intent {
    Update(campfire_application::updates::Request),
    Diagnostics(diagnostics::Command),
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
    ProfileFingerprints(Option<String>),
    Library(campfire_application::room::library::Request),
    ManageRoom(
        campfire_application::session::SessionId,
        campfire_application::room::management::Request,
    ),
    SaveDrafts {
        room_id: String,
        drafts: RoomDraftSnapshot,
    },
    Send(
        TextChannel,
        String,
        Option<Arc<ChatMedia>>,
        Option<MessageTarget>,
    ),
    ChatAction(ChatAction),
    ReadTimeline(campfire_application::chat::timeline::Request),
    MarkRead(String, Option<TextChannel>),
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
        edit: crate::profile_edit::Edit,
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
    pub fn new(setup: Setup) -> std::io::Result<Self> {
        let mode = setup.settings.network_mode.into();
        Self::start_worker(setup, mode)
    }

    fn start_worker(setup: Setup, mode: EndpointMode) -> std::io::Result<Self> {
        let Setup {
            application_version,
            paths,
            settings,
            history,
            attachment_files,
            retention_settings,
            local_avatar,
            identity_store,
            platform,
            updater,
        } = setup;
        let (publish_level, input_level) = tokio::sync::watch::channel(Default::default());
        let (focused_talk, held_talk) = tokio::sync::watch::channel(None);
        let (window_geometry, latest_geometry) = tokio::sync::watch::channel(None);
        let worker_media = platform.media.clone();
        let ui = platform.ui;
        let copy = platform.copy;
        let worker = Worker::start(move |requests, output, contact_output| {
            copy.select_language(&settings.interface_language);
            let retention = RetentionController::load(
                retention_settings,
                Instant::now(),
                retention::emit(&output),
            );
            if settings.bypass_vpn {
                campfire_networking::vpn_bypass::configure(settings.vpn_adapter.as_ref());
            }
            let contacts = ContactsConnection::start(
                paths.settings.clone(),
                settings.contact_profile(),
                settings.friends.clone(),
                mode,
                Arc::new(JsonHistory::new(paths.settings.join("DirectMessages"))),
                identity_store.clone(),
            );
            let resume_monitor = campfire_infrastructure::network_resume::Monitor::new(|_| {})
                .inspect_err(|error| eprintln!("network resume monitor: {error:#}"))
                .ok();
            Controller {
                idle_voice: VoiceState::default(),
                input_level: publish_level,
                focused_talk: held_talk,
                window_geometry: window_geometry::Writer::new(latest_geometry),
                media: worker_media.clone(),
                ui,
                copy,
                output,
                contact_output,
                paths,
                settings,
                local_avatar,
                friend_avatars: Default::default(),
                avatar_picker: None,
                updates: updates::Updates::new(updater),
                diagnostics: diagnostics::Diagnostics::new(application_version),
                friend_notifications: Default::default(),
                invisible_contacts: Default::default(),
                notification_audio: None,
                last_ringtone: None,
                retention,
                contacts,
                resume_monitor,
                contact_address: None,
                contact_profile_pending: false,
                game_activity: Default::default(),
                contact_list_pending: false,
                drafts_need_write: false,
                unread_pending: None,
                file_jobs: files::FileJobs::default(),
                history,
                attachment_files,
                identity_store,
                endpoint_mode: mode,
                calls: calls::Calls::default(),
                share_preview: None,
                preview_decoder: None,
                share_audio_applications: worker_media.audio_applications(),
                room: None,
            }
            .run(requests);
        })?;
        Ok(Self {
            input_level,
            focused_talk,
            window_geometry,
            media: platform.media.clone(),
            worker,
            preferences_save: None,
            avatar_result: None,
            profile_backup: Default::default(),
            voice_preferences: Default::default(),
            sharing: screen_share::Requests::new(platform.media),
        })
    }

    fn queue(&self, intent: Intent) -> Result<(), QueueUnavailable> {
        self.worker.try_send(intent)
    }
}

impl RoomWorkspace for DesktopRoomWorkspace {
    fn profile_fingerprints(&mut self, peer: Option<String>) -> Result<(), QueueUnavailable> {
        self.queue(Intent::ProfileFingerprints(peer))
    }

    fn request_update(
        &mut self,
        request: campfire_application::updates::Request,
    ) -> Result<(), QueueUnavailable> {
        self.queue(Intent::Update(request))
    }
    fn focused_talk(&self, held: Option<campfire_application::profile::preferences::TalkShortcut>) {
        self.focused_talk.send_replace(held);
    }

    fn open(&mut self, request: RoomRequest) -> Result<(), RoomError> {
        self.queue(Intent::Open(request)).map_err(RoomError::Queue)
    }

    fn leave(&mut self) -> Result<(), RoomError> {
        self.queue(Intent::Leave).map_err(RoomError::Queue)
    }

    fn remember_window_geometry(
        &self,
        geometry: campfire_application::desktop::window_geometry::Geometry,
    ) {
        self.window_geometry.send_replace(Some(geometry));
    }

    fn change_library(
        &mut self,
        request: campfire_application::room::library::Request,
    ) -> Result<(), QueueUnavailable> {
        self.queue(Intent::Library(request))
    }

    fn manage_room(
        &mut self,
        session: campfire_application::session::SessionId,
        request: campfire_application::room::management::Request,
    ) -> Result<(), QueueUnavailable> {
        self.queue(Intent::ManageRoom(session, request))
    }

    fn read_timeline(
        &mut self,
        request: campfire_application::chat::timeline::Request,
    ) -> Result<(), QueueUnavailable> {
        self.queue(Intent::ReadTimeline(request))
    }

    fn mark_read(
        &mut self,
        room: String,
        channel: Option<TextChannel>,
    ) -> Result<(), QueueUnavailable> {
        self.queue(Intent::MarkRead(room, channel))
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
        media: Option<Arc<ChatMedia>>,
        reply_to: Option<MessageTarget>,
    ) -> Result<(), RoomError> {
        self.queue(Intent::Send(channel, text, media, reply_to))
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
        self.worker.room_event()
    }

    fn event_signal(&self) -> Arc<dyn EventSignal> {
        self.worker.event_signal()
    }
}

struct Controller {
    game_activity: campfire_infrastructure::game_activity::Activity,
    window_geometry: window_geometry::Writer,
    idle_voice: VoiceState,
    input_level: tokio::sync::watch::Sender<campfire_application::voice::settings::MicrophoneLevel>,
    focused_talk: tokio::sync::watch::Receiver<
        Option<campfire_application::profile::preferences::TalkShortcut>,
    >,
    media: Arc<dyn Media>,
    ui: Arc<dyn DesktopUi>,
    copy: Arc<dyn campfire_application::session::DesktopCopy>,
    output: Output<RoomEvent>,
    contact_output: Output<contact_workspace::Event>,
    paths: DataPaths,
    settings: Settings,
    local_avatar: Option<Avatar>,
    friend_avatars: avatars::RemoteAvatars,
    avatar_picker: Option<avatar_settings::Picker>,
    updates: updates::Updates,
    diagnostics: diagnostics::Diagnostics,
    friend_notifications: friend_online::FriendNotifications,
    invisible_contacts: std::collections::HashSet<campfire_networking::identity::EndpointId>,
    notification_audio: Option<notifications::Playing>,
    last_ringtone: Option<std::time::Instant>,
    retention: RetentionController,
    contacts: ContactsConnection,
    resume_monitor: Option<campfire_infrastructure::network_resume::Monitor>,
    contact_address: Option<campfire_networking::identity::EndpointAddr>,
    contact_profile_pending: bool,
    contact_list_pending: bool,
    drafts_need_write: bool,
    unread_pending: Option<Instant>,
    file_jobs: files::FileJobs,
    history: HistoryService,
    attachment_files: LocalAttachments,
    identity_store: Arc<dyn IdentityStore>,
    endpoint_mode: EndpointMode,
    share_preview: Option<screen_share::PreviewJob>,
    preview_decoder: Option<JoinHandle<()>>,
    share_audio_applications: Box<dyn crate::platform::AudioApplications>,
    calls: calls::Calls,
    room: Option<Session>,
}

struct Session {
    policy: management::Policy,
    timeline: timeline::Reads,
    quality: quality::Report,
    connection: RoomConnection,
    name: Option<String>,
    private_call: bool,
    invite: Option<Invite>,
    mapping_pending: bool,
    room: Option<RoomInfo>,
    terminal_failure: Option<ConnectionCause>,
    own_id: String,
    members: Vec<campfire_networking::room::Member>,
    avatars: avatars::RemoteAvatars,
    publish_avatar: bool,
    friend_deliveries: std::collections::HashMap<String, std::time::Instant>,
    index: Index,
    history_available: bool,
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
        self.publish_updates();
        self.resume_pending_admission();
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
                Ok(Intent::Update(request)) => self.update_request(request),
                Ok(Intent::Diagnostics(command)) => {
                    self.request_diagnostics(command, monitor.is_some())
                }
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
                Ok(Intent::Leave) => self.leave_room(),
                Ok(Intent::ProfileFingerprints(peer)) => self.send_profile_fingerprints(peer),
                Ok(Intent::Library(request)) => self.change_library(request),
                Ok(Intent::ManageRoom(session, request)) => self.manage_room(session, request),
                Ok(Intent::SaveDrafts { room_id, drafts }) => {
                    self.remember_drafts(room_id, drafts);
                    self.persist_drafts();
                }
                Ok(Intent::Send(channel, text, media, reply_to)) => {
                    let event = match self.send(channel, text, media, reply_to) {
                        Ok(()) => RoomEvent::SendAccepted,
                        Err(error) => RoomEvent::SendFailed(error),
                    };
                    self.output.send(event);
                }
                Ok(Intent::ChatAction(action)) => self.apply_chat_action(action),
                Ok(Intent::ReadTimeline(request)) => self.read_timeline(request),
                Ok(Intent::MarkRead(room, channel)) => self.mark_read(room, channel),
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
            if self.game_activity.poll(
                &self.settings.game_activity,
                self.settings.profile_presence.mode
                    != campfire_application::profile::status::Mode::Invisible,
            ) {
                self.publish_profile_change();
                self.output
                    .send(RoomEvent::GameActivity(self.public_game()));
            }
            if let Some(monitor) = &self.resume_monitor {
                self.contacts.resume_pending(
                    monitor,
                    self.room.as_ref().map(|session| &session.connection),
                );
            }
            self.poll_contacts();
            self.poll_room();
            self.poll_timeline();
            self.persist_unread(false);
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
            self.poll_friend_notifications();
            self.poll_updates();
            self.diagnostics.poll();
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
            self.window_geometry.poll(&self.paths.settings, false);
        }
        // Native close may follow immediately after accepting a draft or report request.
        for request in requests.try_iter() {
            match request {
                Intent::SaveDrafts { room_id, drafts } => self.remember_drafts(room_id, drafts),
                Intent::MarkRead(room, channel) => self.mark_read(room, channel),
                Intent::Diagnostics(command @ diagnostics::Command::Export { .. }) => {
                    self.request_diagnostics(command, monitor.is_some());
                }
                _ => {}
            }
        }
        self.persist_drafts();
        self.persist_unread(true);
        self.window_geometry.poll(&self.paths.settings, true);
        self.diagnostics.finish_export();
        self.stop_retention();
        self.cancel_calls();
        self.room.take();
        let _ = self.contacts.stop_and_wait();
    }

    fn open(&mut self, request: RoomRequest) -> Result<(), RoomError> {
        if self.updates.installing() {
            return Err(RoomError::Queue(QueueUnavailable::Closed));
        }
        let entry = crate::room_entry::resolve(request, &self.settings.rooms)?;
        if let Some(invite) = entry
            .invitation
            .as_ref()
            .filter(|invite| pending_admission::may_wait(invite))
        {
            let id = invite.room_id();
            self.remember_pending_admission(id, invite);
        } else {
            self.clear_pending_admission();
        }
        self.cancel_calls();
        self.open_session(entry.invitation, entry.name, None);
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
            policy: Default::default(),
            timeline: Default::default(),
            quality: Default::default(),
            room: None,
            terminal_failure: None,
            own_id: String::new(),
            members: Vec::new(),
            avatars: avatars::RemoteAvatars::default(),
            publish_avatar: self.settings.avatar.is_some(),
            friend_deliveries: Default::default(),
            index: Default::default(),
            history_available: false,
            publish_invitation: false,
            transfers: files::Transfers::default(),
            shared_pins: Vec::new(),
            message_changes: chat_actions::Changes::default(),
            reactions: crate::chat::reactions::ReactionState::default(),
            voice: WorkspaceVoice::with_idle_state(
                self.idle_voice,
                self.ui.talk_input(self.copy.talk_shortcut_label()),
            ),
            sharing: screen_share::Session::new(self.media.room_media()),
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
        media: Option<Arc<ChatMedia>>,
        reply_to: Option<MessageTarget>,
    ) -> Result<(), RoomError> {
        let Some(session) = self.room.as_ref().filter(|session| session.room.is_some()) else {
            return Err(RoomError::NotConnected);
        };
        text.truncate(text.trim_end().len());
        if text.is_empty() && media.is_none() {
            return Err(RoomError::EmptyMessage);
        }
        if media
            .as_ref()
            .is_some_and(|media| !media.has_valid_metadata())
        {
            return Err(RoomError::InvalidMedia);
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
                media: media.map(Arc::unwrap_or_clone),
                reply_to,
            })
            .map_err(RoomError::Queue)
    }

    fn poll_contacts(&mut self) {
        self.publish_pending_friends();
        if self.contact_profile_pending {
            let activity = self.public_game();
            self.contact_profile_pending = matches!(
                self.contacts.commands().try_send_with(&mut || {
                    let mut profile = self.settings.contact_profile();
                    profile.presence.activity = activity.clone();
                    contacts_actor::Command::Profile(profile)
                }),
                Err(QueueUnavailable::Full)
            );
        }
        let mut route_changed = false;
        for _ in 0..EVENTS_PER_TICK {
            match self.contacts.try_event() {
                Some(contacts_actor::Event::Ready(address)) => {
                    route_changed = true;
                    if let Some(session) = &self.room {
                        session.connection.publish_contact(address.clone());
                    }
                    self.contact_address = Some(address);
                    self.send_management_snapshot();
                }
                Some(contacts_actor::Event::RouterMappingChanged) => route_changed = true,
                Some(contacts_actor::Event::Status(status)) => {
                    self.output.send(RoomEvent::Status(status))
                }
                Some(event) => self.forward_contact_event(event),
                None => break,
            }
        }
        if route_changed {
            self.output.send(RoomEvent::NetworkSettings(
                campfire_application::network_settings::Event::RouteChanged(
                    self.contacts.network_route(),
                ),
            ));
        }
    }

    fn public_game(&self) -> Option<String> {
        self.game_activity.public_name(
            &self.settings.game_activity,
            self.settings.profile_presence.mode
                != campfire_application::profile::status::Mode::Invisible,
        )
    }

    fn in_voice(&self) -> bool {
        self.room
            .as_ref()
            .is_some_and(|session| session.voice.state().channel.is_some())
    }

    fn apply_voice(&mut self, request: VoiceRequest) {
        let activity = self.public_game();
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
                opening.voice = WorkspaceVoice::with_idle_state(
                    self.idle_voice,
                    self.ui.talk_input(self.copy.talk_shortcut_label()),
                );
            }
            self.output.send(RoomEvent::VoiceChanged(self.idle_voice));
            return;
        };
        let result = session
            .voice
            .apply(request, &session.connection, &self.settings)
            .map_err(RoomError::Voice);
        session.publish_presence(&self.settings, activity.as_deref());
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
                    if session.room.as_ref().is_some_and(|room| {
                        self.settings.pending_room_admission.as_ref() == Some(&room.id)
                    }) {
                        self.clear_pending_admission();
                    }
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
        let activity = self.public_game();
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
            session.publish_presence(&self.settings, activity.as_deref());
            session.publish_quality(&self.output);
            if let Some(channel) = session.poll_changes(&self.history, &self.output)
                && let Some(room) = session.room.as_ref().filter(|room| !room.private_call)
                && session.history_available
                && self.settings.read_markers.count(&channel.scope(&room.id)) > 0
                && unread::reconcile_channel(&mut self.settings, session, &room.id, channel)
            {
                unread::schedule(&mut self.unread_pending);
                self.output.send(RoomEvent::Unread(unread::snapshot(
                    &self.settings,
                    &room.id,
                )));
            }
            session.transfers.poll(&self.output);
            if !self.updates.installing() {
                session.start_next_image(&self.attachment_files, &self.output);
            }
        }
    }

    fn apply_event(&mut self, event: Event) {
        let policy_changed = matches!(
            &event,
            Event::Ready { .. }
                | Event::InvitationUpdated(_)
                | Event::MemberAccess(_)
                | Event::AdmissionDelegations(_)
                | Event::RouterMapping(_)
        );
        let Some(session) = &mut self.room else {
            return;
        };
        match event {
            Event::MemberAccess(decisions) => {
                session.policy.revoked = decisions
                    .iter()
                    .filter_map(|decision| decision.revoked_member())
                    .collect();
            }
            Event::AdmissionDelegations(decisions) => {
                session.policy.organizers = decisions
                    .iter()
                    .map(|decision| decision.organizer())
                    .collect();
            }
            Event::Ready { mut invite, own_id } => {
                if let Some(address) = &self.contact_address {
                    session.connection.publish_contact(address.clone());
                }
                session.own_id = own_id;
                if let Some(name) = session.name.take() {
                    invite.name = name;
                }
                let id = invite.room_id();
                if !session.private_call
                    && invite.host.id.to_string() == session.own_id
                    && self.settings.pending_room_admission.as_ref() == Some(&id)
                {
                    self.settings.pending_room_admission = None;
                }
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
                    selected_voice_channel: self
                        .settings
                        .selected_voice_channels
                        .get(&id)
                        .filter(|_| !session.private_call)
                        .copied()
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
                session.history_available = history_error.is_none();
                if !session.private_call && session.history_available {
                    if unread::reconcile(&mut self.settings, session, &id) {
                        unread::schedule(&mut self.unread_pending);
                    }
                    self.output
                        .send(RoomEvent::Unread(unread::snapshot(&self.settings, &id)));
                }
                let history = records
                    .into_iter()
                    .flatten()
                    .map(|record| session.message_view(record.message))
                    .collect();
                session.room = Some(room.clone());
                session.room_name_pending = true;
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
            Event::ConnectionStatus(status) => session.sharing.set_connections(status),
            Event::Members(members) => {
                if members.len() > 1
                    && session.room.as_ref().is_some_and(|room| {
                        !room.private_call
                            && self.settings.pending_room_admission.as_ref() == Some(&room.id)
                    })
                {
                    self.clear_pending_admission();
                }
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
                session.mapping_pending = matches!(
                    status,
                    campfire_networking::room::PortMappingStatus::Pending
                )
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
                    if let Some(room) = session.room.as_ref().filter(|room| !room.private_call)
                        && self.settings.read_markers.receive(
                            &message.channel.scope(&room.id),
                            &message,
                            &session.own_id,
                        )
                    {
                        unread::schedule(&mut self.unread_pending);
                        self.output.send(RoomEvent::Unread(unread::snapshot(
                            &self.settings,
                            &room.id,
                        )));
                    }
                    session.transfers.enqueue_images(&message, &session.own_id);
                    let attention = notifications::message_attention(
                        &*self.copy,
                        &self.settings,
                        &session.own_id,
                        &message,
                        || {
                            session
                                .members
                                .iter()
                                .map(|member| (member.address.id.to_string(), member.name.clone()))
                                .collect()
                        },
                        || {
                            message
                                .author
                                .parse()
                                .ok()
                                .and_then(|id| session.avatars.get(id).cloned())
                                .or_else(|| {
                                    self.settings
                                        .friends
                                        .iter()
                                        .find(|friend| friend.room_peer == message.author)
                                        .and_then(|friend| {
                                            self.friend_avatars.get(friend.address.id)
                                        })
                                        .cloned()
                                })
                        },
                    );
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
                let settled = session.room.as_ref().is_some_and(|room| {
                    !room.private_call
                        && self.settings.pending_room_admission.as_ref() == Some(&room.id)
                }) && matches!(status, Notice::Reconnecting);
                if let Notice::Connection(Operation::Room, cause) = &status {
                    session.terminal_failure = Some(cause.clone());
                }
                if settled {
                    self.clear_pending_admission();
                }
                self.output.send(RoomEvent::Status(status));
            }
            _ => {}
        }
        if policy_changed
            && let Some(snapshot) = self
                .room
                .as_ref()
                .and_then(|session| session.policy_snapshot(&self.settings))
        {
            self.output.send(RoomEvent::Management(snapshot));
        }
    }
}

impl Session {
    fn publish_presence(&mut self, settings: &Settings, activity: Option<&str>) {
        let state = self.voice.state();
        let speaking = self.voice.speaking();
        let advertised = (state, speaking);
        let capture = self.sharing.presence();
        let named_room = self.room.as_ref().filter(|_| self.room_name_pending);
        if named_room.is_none()
            && !self.sharing.telemetry_pending()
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
                profile.activity = activity.map(str::to_owned);
                let mut presence = Presence::profile_update(
                    profile,
                    named_room.map(|room| settings.room_display_name(Some(&room.id))),
                    state.muted,
                    state.deafened,
                    speaking,
                );
                presence.sharing = capture.0;
                presence.system_audio = capture.1;
                self.sharing.fill_media_report(&mut presence);
                Command::Presence(presence)
            })
            .is_ok()
        {
            self.published_voice = Some(advertised);
            self.sharing.advertised = capture;
            self.sharing.telemetry_sent();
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
        message.files().cloned().collect()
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
        media_payload: message.media.map(Arc::new),
        timestamp: message.timestamp,
        channel: message.channel,
    }
}

#[cfg(feature = "test-support")]
#[doc(hidden)]
pub mod test_support {
    pub use super::avatars::tests::changed_or_departed_members_discard_stale_images;
    pub use super::avatars::tests::pending_avatar_request_retries_after_full_queue_and_waits_for_response;
    #[cfg(target_os = "linux")]
    pub use super::calls::tests::loopback_workspaces_cancel_accept_and_leave_room_calls;
    #[cfg(target_os = "linux")]
    pub use super::calls::tests::loopback_workspaces_cancel_and_confirm_private_contact_calls;
    pub use super::profile_backup::tests::dismissing_settings_invalidates_a_late_file_selection;
    pub use super::retention::tests::a_slow_event_consumer_does_not_shorten_the_cleanup_retry_delay;
    pub use super::retention::tests::cleanup_retries_busy_rooms_and_releases_the_deferred_room_when_it_closes;
    pub use super::retention::tests::opening_a_room_drains_already_committed_cleanup_events;
    pub use super::screen_share::playback::tests::explicit_preview_and_live_decoder_share_the_same_packet_bytes;
    pub use super::tests::diagnostics_export_keeps_live_counts_and_omits_profile_details;
    pub use super::tests::room_entry_receives_the_invitation_error_and_the_final_shared_socket_failure;
    pub use super::voice::tests::workspace_starts_without_audio_and_transmission_requires_an_open_gate;
    pub use super::voice_preferences::tests::applying_voice_preferences_preserves_the_portable_profile_format;
    pub use super::voice_preferences::tests::closed_monitor_preserves_its_terminal_status;
    pub use super::voice_preferences::tests::closing_a_queued_monitor_cancels_it_before_devices_open;
    pub use crate::event_signal::test_support::wake_is_retained_and_coalesced_until_the_window_drains_events;
}
