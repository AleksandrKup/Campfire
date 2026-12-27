//! Run room chat and voice behind the Application workspace port.
use crate::platform::{DesktopUi, Media};

use crate::{
    chat::MessageKey,
    profile_settings::{self, Settings},
    storage::DataPaths,
};
use campfire_application::{
    calls as call_workspace,
    chat::drafts::RoomDraftSnapshot,
    chat::media::ChatMedia,
    chat::room_actions::{ChatAction, MessageTarget},
    chat::room_files::FileRequest,
    chat::room_reactions::ReactionRequest,
    contacts as contact_workspace,
    history::{RetentionSettings, retention::Controller as RetentionController},
    profile::{Avatar, SaveError},
    room::{
        RoomEvent, RoomInfo, RoomRequest, TextChannel, VoiceChannel, VoiceRequest, VoiceState,
        notice::{ConnectionCause, Notice},
    },
    session::IdentityStore,
};
use campfire_networking::{
    history::{HistoryService, Index},
    room::{Command, InvitationLifetime, Invite},
};

mod avatar_settings;
mod avatars;
mod call_layout;
mod calls;
mod chat_actions;
mod chat_messages;
mod contacts;
mod diagnostics;
mod drafts;
mod files;
mod friend_avatars;
mod friend_online;
mod friends;
mod handle;
mod handoff;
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
mod room_events;
mod room_lifecycle;
pub mod screen_share;
#[cfg(feature = "test-support")]
mod tests;
mod timeline;
mod unread;
pub use unread::saved as read_unread_rooms;
mod updates;
mod voice;
mod voice_preferences;
mod window_geometry;
use chat_messages::message_view;
use room_lifecycle::{RememberedInvitation, remember_invitation};
use voice::WorkspaceVoice;

use crate::worker::{Output, Worker};
use campfire_infrastructure::attachments::LocalAttachments;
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
        mpsc::{self, Receiver, SyncSender},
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

/// The UI checks this only for shutdown. Each room has a distinct backlog,
/// so dropping a failed room can never keep a later session busy.
#[derive(Default)]
struct HistoryActivity {
    backlog: std::sync::Mutex<Option<campfire_networking::room::ChatBacklog>>,
    processing: std::sync::atomic::AtomicBool,
}

impl HistoryActivity {
    fn pending(&self) -> bool {
        self.backlog
            .lock()
            .unwrap()
            .as_ref()
            .is_some_and(|chat| chat.pending())
            || self.processing.load(std::sync::atomic::Ordering::Acquire)
    }

    fn set_processing(&self, busy: bool) {
        self.processing
            .store(busy, std::sync::atomic::Ordering::Release);
    }

    fn retire(&self) {
        self.set_processing(true);
        self.backlog.lock().unwrap().take();
    }
}

pub struct DesktopRoomWorkspace {
    history: HistoryService,
    history_activity: Arc<HistoryActivity>,
    handoff: handoff::Requests,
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
    Handoff(campfire_application::profile::handoff::Request),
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

struct Controller {
    handoff: handoff::Coordinator,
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
    friend_avatars: friend_avatars::FriendAvatars,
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
    retired_writes: chat_actions::RetiredWrites,
    history_activity: Arc<HistoryActivity>,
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
    opening_room_id: Option<String>,
    resume_voice: Option<VoiceChannel>,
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
    pending_send: Option<String>,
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
        if self.handoff.away {
            self.run_standby(requests);
            return;
        }
        self.send_contacts_snapshot();
        self.send_management_snapshot();
        self.publish_retention();
        self.publish_updates();
        if !self.resume_handoff() {
            self.resume_pending_admission();
        }
        let mut monitor: Option<voice_preferences::LocalMonitor> = None;
        while !self.output.stopping() {
            let timeout = if self
                .room
                .as_ref()
                .is_some_and(|room| room.sharing.is_watching())
            {
                Duration::from_millis(8)
            } else if self.room.is_some() || self.retired_writes.awaiting_publication() {
                POLL_INTERVAL
            } else {
                Duration::from_millis(100)
            };
            match requests.recv_timeout(timeout) {
                // After durable release the old profile must not re-open a
                // room or process a queued mutation while waiting for the ACK.
                Ok(_) if self.handoff.released() => {}
                Ok(Intent::Handoff(request)) => self.handoff_request(request),
                Ok(Intent::Update(request)) => self.update_request(request),
                Ok(Intent::Diagnostics(command)) => {
                    self.request_diagnostics(command, monitor.is_some())
                }
                Ok(Intent::Avatar { request, complete }) => {
                    self.apply_avatar_request(request, complete)
                }
                Ok(Intent::ProfileBackup(command)) => {
                    if !self.handoff.busy() {
                        self.apply_profile_backup(command)
                    }
                }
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
                    if let Err(error) = self.send(channel, text, media, reply_to) {
                        self.output.send(RoomEvent::SendFailed(error));
                    }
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
            self.poll_handoff();
            if self.handoff.restart_pending() {
                break;
            }
            if self.handoff.released() {
                continue;
            }
            if self.game_activity.poll(
                &self.settings.game_activity,
                self.settings.profile_presence.mode
                    != campfire_application::profile::status::Mode::Invisible,
            ) {
                self.publish_profile_change();
                self.output.send(RoomEvent::GameActivity {
                    title: self.public_game(),
                    error: self.game_activity.error.clone(),
                });
            }
            if let Some(monitor) = &self.resume_monitor {
                self.contacts.resume_pending(
                    monitor,
                    self.room.as_ref().map(|session| &session.connection),
                );
            }
            self.poll_contacts();
            self.poll_friend_avatars();
            self.poll_room();
            self.poll_retired_writes();
            self.history_activity.set_processing(
                !self.retired_writes.is_empty()
                    || self
                        .room
                        .as_ref()
                        .is_some_and(|room| room.message_changes.busy_for_update()),
            );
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
            if !self.handoff.busy() {
                self.poll_updates();
            }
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
        self.finish_handoff();
        // Native close may follow immediately after accepting a persistent change.
        for request in requests.try_iter() {
            match request {
                Intent::SaveDrafts { room_id, drafts } => self.remember_drafts(room_id, drafts),
                Intent::MarkRead(room, channel) => self.mark_read(room, channel),
                Intent::ScreenShare(
                    session,
                    request @ campfire_application::screen_share::Request::SetVolume { .. },
                ) => self.apply_screen_share(session, request),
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
        self.retire_room();
        self.finish_history();
        let _ = self.contacts.stop_and_wait();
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
    pub use super::chat_actions::context_tests::a_blocked_context_read_never_blocks_its_caller_or_creates_parallel_readers;
    pub use super::chat_actions::context_tests::closing_a_room_finishes_accepted_message_changes;
    pub use super::files::tests::{
        file_catalog_keeps_media_filters_timestamps_and_old_pages,
        file_locator_error_does_not_prevent_a_later_retry,
        file_locator_is_bounded_reuses_worker_and_discards_replaced_sessions,
        file_progress_preserves_resume_rate_and_failure_reason,
    };
    pub use super::friend_avatars::tests::{
        friend_avatar_removal_and_new_delivery_win_over_pending_restore,
        friend_avatar_restores_legacy_png_and_survives_restart_and_replacement,
    };
    pub use super::handoff::tests::{
        device_handoff_journal, device_handoff_pair, device_handoff_round_trip,
        switching_rooms_finishes_the_previous_rooms_deletion,
    };
    pub use super::profile_backup::tests::dismissing_settings_invalidates_a_late_file_selection;
    pub use super::retention::tests::a_slow_event_consumer_does_not_shorten_the_cleanup_retry_delay;
    pub use super::retention::tests::cleanup_retries_busy_rooms_and_releases_the_deferred_room_when_it_closes;
    pub use super::retention::tests::opening_a_room_drains_already_committed_cleanup_events;
    pub use super::screen_share::playback::tests::{
        explicit_preview_and_live_decoder_share_the_same_packet_bytes,
        restoring_a_hidden_preview_decodes_the_first_requested_keyframe,
        screen_audio_output_failure_retries_without_spam_and_recovers,
    };
    pub use super::tests::diagnostics_export_keeps_live_counts_and_omits_profile_details;
    pub use super::tests::installs_wait_for_unsaved_history;
    pub use super::tests::room_entry_receives_the_invitation_error_and_the_final_shared_socket_failure;
    pub use super::voice::tests::workspace_starts_without_audio_and_transmission_requires_an_open_gate;
    pub use super::voice_preferences::tests::applying_voice_preferences_preserves_the_portable_profile_format;
    pub use super::voice_preferences::tests::closed_monitor_preserves_its_terminal_status;
    pub use super::voice_preferences::tests::closing_a_queued_monitor_cancels_it_before_devices_open;
    pub use crate::event_signal::test_support::wake_is_retained_and_coalesced_until_the_window_drains_events;
}
