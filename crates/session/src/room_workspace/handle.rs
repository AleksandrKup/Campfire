use super::{
    Controller, DesktopRoomWorkspace, Intent, Setup, calls, diagnostics, files, retention,
    screen_share, updates, window_geometry,
};
use crate::worker::Worker;
use campfire_application::{
    calls as call_workspace, chat::drafts::RoomDraftSnapshot, chat::media::ChatMedia,
    chat::room_actions::ChatAction, chat::room_actions::ChatActionError,
    chat::room_actions::MessageTarget, chat::room_files::FileError, chat::room_files::FileRequest,
    chat::room_reactions::ReactionError, chat::room_reactions::ReactionRequest,
    history::retention::Controller as RetentionController, room::RoomError, room::RoomEvent,
    room::RoomRequest, room::RoomWorkspace, room::TextChannel, room::VoiceRequest,
    room::VoiceState, session::EventSignal, session::QueueUnavailable,
};
use campfire_infrastructure::history::JsonHistory;
use campfire_networking::{mode::EndpointMode, session::ContactsConnection};
use std::{sync::Arc, time::Instant};

impl DesktopRoomWorkspace {
    pub fn new(setup: Setup) -> std::io::Result<Self> {
        let mode = setup.settings.network_mode.into();
        Self::start_worker(setup, mode)
    }

    pub(super) fn start_worker(setup: Setup, mode: EndpointMode) -> std::io::Result<Self> {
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
        let away = crate::handoff::is_away(&paths.settings).map_err(std::io::Error::other)?;
        let (handoff, coordinator) = super::handoff::channel(away);
        let worker_media = platform.media.clone();
        let ui = platform.ui;
        let copy = platform.copy;
        let history_status = history.clone();
        let history_activity = Arc::<super::HistoryActivity>::default();
        let worker_activity = history_activity.clone();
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
                if away {
                    "Campfire".into()
                } else {
                    settings.contact_profile()
                },
                if away {
                    Vec::new()
                } else {
                    settings.friends.clone()
                },
                mode,
                Arc::new(JsonHistory::new(paths.settings.join("DirectMessages"))),
                if away {
                    Arc::new(crate::handoff::StandbyIdentities)
                } else {
                    identity_store.clone()
                },
            );
            let resume_monitor = campfire_infrastructure::network_resume::Monitor::new(|_| {})
                .inspect_err(|error| eprintln!("network resume monitor: {error:#}"))
                .ok();
            let friend_avatars = super::friend_avatars::FriendAvatars::open(
                &paths.settings,
                settings.friends.iter().map(|friend| friend.address.id),
            );
            Controller {
                handoff: coordinator,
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
                friend_avatars,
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
                retired_writes: Default::default(),
                history_activity: worker_activity,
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
            history: history_status,
            history_activity,
            handoff,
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

    pub(super) fn queue(&self, intent: Intent) -> Result<(), QueueUnavailable> {
        self.worker.try_send(intent)
    }
}

impl RoomWorkspace for DesktopRoomWorkspace {
    fn history_write_state(&self) -> campfire_application::history::HistoryWriteState {
        use campfire_application::history::HistoryWriteState;
        let busy = self.history_activity.pending();
        match self.history.write_state() {
            HistoryWriteState::Idle if busy => HistoryWriteState::Writing,
            state => state,
        }
    }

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
