mod attachment_offer;
use crate::call_states::CallSignal;
use crate::chat::ChatMessage;
use crate::clock::timestamp;
use crate::contact_model::normalized_display_name;
use crate::identifiers::random_id;
use crate::video_wire::VideoSendPressure;
use anyhow::Result;
pub(crate) use attachment_offer::RoomAttachmentOutbox;
use bytes::Bytes;
use campfire_application::chat::attachment_storage::PreparedBatch;
use campfire_application::room::notice::{Notice, Operation};
use campfire_application::session::IdentityStore;
use campfire_infrastructure::{
    attachments::LocalAttachments,
    profile_avatar::{AvatarDigest, ProfileAvatar},
};
use iroh::{Endpoint, EndpointAddr, endpoint::presets};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, mpsc as standard_channel},
};
use tokio::sync::mpsc;
pub(crate) mod access;
pub use access::{AccessDecision, export_profile_access, validate_profile_access};
pub(crate) mod admission;
pub use admission::handoff::Membership;
mod continuity;
pub use continuity::RoomContinuation;
#[cfg(feature = "test-support")]
pub(crate) mod admission_tests;
#[cfg(feature = "test-support")]
pub(crate) mod avatar_tests;
pub(crate) mod connections;
pub(crate) mod delegations;
pub use delegations::{
    AdmissionDelegation, export_profile_delegations, validate_profile_delegations,
};
pub(crate) mod discovery;
#[cfg(feature = "test-support")]
pub(crate) mod discovery_tests;
pub(crate) mod event_bridge;
pub use event_bridge::ChatBacklog;
#[cfg(feature = "test-support")]
mod fixture_activity;
#[cfg(feature = "test-support")]
pub(crate) mod invitation_tests;
pub(crate) mod invitations;
#[cfg(feature = "test-support")]
pub(crate) mod load_tests;
pub(crate) mod pins;
pub(crate) mod private_calls;
pub use pins::SharedPin;
mod profile_restore;
#[cfg(feature = "test-support")]
#[doc(hidden)]
pub mod profile_restore_fixture;
pub(crate) mod protocol;
pub use profile_restore::ProfilePolicies;
pub(crate) mod recent_messages;
pub(crate) mod runtime;
mod screens;
pub(crate) mod stream_viewers;
#[cfg(feature = "test-support")]
pub(crate) mod tests;
pub(crate) mod voice;
pub use invitations::{InvitationLifetime, InvitationValidity};
use protocol::RoomMessage;
pub use protocol::{Invite, Member, Presence, default_room_name};
#[cfg(feature = "test-support")]
pub(crate) use protocol::{ViewerStreamDrops, ViewerStreamSample, VoiceLinkSample};
pub const MAX_VIEWER_STREAM_SAMPLES: usize = 512;
pub use screens::ScreenDelivery;
pub use voice::{CaptureVoiceSender, VoiceEvents, VoiceSender, VoiceSubscription};
pub(super) const ALPN: &[u8] = b"campfire/room/17";
const MAX_CONTROL_PACKET_BYTES: usize = 256 * 1024;

pub fn loopback_endpoint_builder() -> Result<iroh::endpoint::Builder> {
    Ok(Endpoint::builder(presets::Minimal)
        .relay_mode(iroh::RelayMode::Disabled)
        .net_report_config(iroh::endpoint::NetReportConfig::minimal())
        .portmapper_config(iroh::endpoint::PortmapperConfig::Disabled)
        .clear_ip_transports()
        .bind_addr((std::net::Ipv4Addr::LOCALHOST, 0))?)
}

pub enum Command {
    NetworkChanged,
    #[cfg(feature = "test-support")]
    InspectFixtureConnections(std::sync::mpsc::Sender<fixture_activity::FixtureSnapshot>),
    #[cfg(feature = "test-support")]
    BlockFixtureDial {
        peer: iroh::PublicKey,
        completed: std::sync::mpsc::Sender<()>,
    },
    #[cfg(feature = "test-support")]
    RetryFixtureAdmissionOnce {
        peer: iroh::PublicKey,
        failure: campfire_application::room::admission::AdmissionFailure,
        armed: std::sync::mpsc::Sender<()>,
        observed: std::sync::mpsc::Sender<()>,
    },
    #[cfg(feature = "test-support")]
    DisconnectFixturePeer {
        peer: String,
        completed: std::sync::mpsc::Sender<bool>,
    },
    PrepareOrganizerInvitation,
    SetAdmissionDelegation {
        member: iroh::PublicKey,
        may_admit: bool,
    },
    SetSharedPin {
        key: crate::chat::MessageKey,
        pinned: bool,
    },
    SetMemberAccess {
        member: iroh::PublicKey,
        revoked: bool,
    },
    CreateInvitation(InvitationLifetime),
    AdmissionDecision {
        id: String,
        allow: bool,
    },
    Text {
        id: String,
        channel: crate::chat::channels::TextChannel,
        text: String,
        media: Option<crate::chat::media::ChatMedia>,
        reply_to: Option<crate::chat::replies::ReplyReference>,
    },
    OfferFiles {
        paths: Vec<PathBuf>,
        clipboard_images: Vec<std::sync::Arc<[u8]>>,
        channel: crate::chat::channels::TextChannel,
        text: String,
    },
    ChangeMessage(crate::chat::revisions::MessageChange),
    Reaction(crate::chat::reactions::ReactionChange),
    Watch {
        peer: String,
        enabled: bool,
    },
    RequestVideoKeyframe(String),
    Presence(Presence),
    ShareStopped {
        presence: Presence,
        cleared: tokio::sync::oneshot::Sender<()>,
    },
    SetAvatar(Option<ProfileAvatar>),
    FetchAvatar {
        peer: String,
        digest: AvatarDigest,
    },
    FriendRequest {
        peer: String,
        profile: crate::contact_model::Friend,
    },
    FriendAccepted {
        peer: String,
        request_token: String,
        profile: crate::contact_model::Friend,
    },
    FriendDeclined {
        peer: String,
        request_token: String,
    },
    FriendCancelled {
        peer: String,
        request_token: String,
    },
    FriendDecisionAck {
        peer: String,
        request_token: String,
    },
    Ring {
        channel: crate::voice_channels::VoiceChannel,
        call_id: String,
        recipients: Option<std::collections::BTreeSet<String>>,
    },
    CallSignal {
        peer: String,
        signal: CallSignal,
    },
    Download {
        peer: String,
        request: crate::files::DownloadRequest,
    },
    VerifyFile(crate::chat::attachments::Attachment),
    #[cfg(feature = "test-support")]
    Stop,
}
pub enum Event {
    AdmissionDelegations(Vec<AdmissionDelegation>),
    SharedPins(Vec<SharedPin>),
    SharedPinApplied {
        key: crate::chat::MessageKey,
        pinned: bool,
        success: bool,
    },
    MemberAccess(Vec<AccessDecision>),
    AccessRevoked,
    Reaction {
        actor: String,
        change: crate::chat::reactions::ReactionChange,
    },
    InvitationUpdated(Invite),
    AdmissionRequested {
        id: String,
        member: Member,
    },
    AdmissionFinished(String),
    RouterMapping(PortMappingStatus),
    Ready {
        invite: Invite,
        own_id: String,
    },
    Members(Vec<Member>),
    Avatar {
        peer: String,
        avatar: ProfileAvatar,
    },
    ConnectionStatus(HashMap<String, crate::connection_status::ConnectionStatus>),
    Message(ChatMessage),
    MessageChanged {
        author: String,
        change: crate::chat::revisions::MessageChange,
    },
    Status(Notice),
    FileOfferFinished {
        success: bool,
    },
    FileSaved {
        id: String,
        path: PathBuf,
    },
    FileVerified {
        id: String,
        result: Result<(), String>,
    },
    FriendRequest {
        peer: String,
        profile: crate::contact_model::Friend,
    },
    FriendAccepted {
        peer: String,
        request_token: String,
        profile: crate::contact_model::Friend,
    },
    Ring {
        channel: crate::voice_channels::VoiceChannel,
        peer: String,
        name: String,
        call_id: Option<String>,
    },
    OutgoingRoomCall {
        call_id: String,
        targets: Vec<Member>,
    },
    CallAnswered {
        peer: String,
        signal: CallSignal,
    },
    FriendDeclined {
        peer: String,
        request_token: String,
    },
    FriendCancelled {
        peer: String,
        request_token: String,
    },
    FriendDecisionAck {
        peer: String,
        request_token: String,
    },
}
#[derive(Clone)]
pub enum PortMappingStatus {
    Pending,
    Active {
        external: std::net::SocketAddrV4,
        local: std::net::SocketAddrV4,
    },
    Unavailable(campfire_application::network_settings::upnp::MappingFailure),
}

/// Leave at least half the shared shutdown deadline for sending queued edits.
pub fn closing_write_budget() -> std::time::Duration {
    connections::CHAT_DRAIN_TIMEOUT / 2
}

pub struct RoomHandle {
    #[cfg(feature = "test-support")]
    stopped: standard_channel::Receiver<()>,
    shutdown: tokio::sync::watch::Sender<bool>,
    pub commands: mpsc::Sender<Command>,
    contact_address: tokio::sync::watch::Sender<Option<EndpointAddr>>,
    pub events: standard_channel::Receiver<Event>,
    initial_history: event_bridge::InitialHistory,
    pub(crate) chat_backlog: ChatBacklog,
    pub(crate) edits_full: std::sync::Arc<std::sync::atomic::AtomicBool>,
    pub audio: VoiceSender,
    pub audio_events: VoiceEvents,
    pub system_audio: mpsc::Sender<campfire_audio::desktop_capture::CapturedAudio>,
    pub(crate) system_audio_rejected: Arc<std::sync::atomic::AtomicU64>,
    #[cfg(feature = "test-support")]
    pub system_audio_events: standard_channel::Receiver<(String, Bytes)>,
    pub screen: mpsc::Sender<crate::video_wire::CapturedVideo>,
    pub screen_delivery: ScreenDelivery,
    #[cfg(feature = "test-support")]
    pub screen_events: standard_channel::Receiver<(String, Bytes)>,
    pub(crate) uploads: crate::files::uploads::Uploads,
    pub video_send_pressure: Arc<VideoSendPressure>,
}
impl RoomHandle {
    #[cfg(feature = "test-support")]
    pub fn send_screen_audio(&self, bytes: Bytes) -> Result<()> {
        let audience = self
            .video_send_pressure
            .audio_audience()
            .expect("expected an active viewer");
        self.system_audio.blocking_send(
            campfire_audio::desktop_capture::CapturedAudio::fixture(audience, false, bytes),
        )?;
        Ok(())
    }

    pub(crate) fn take_remaining_events(&mut self) -> standard_channel::Receiver<Event> {
        self.initial_history.retain_on_close();
        std::mem::replace(&mut self.events, standard_channel::channel().1)
    }

    pub(crate) fn remaining_history(
        &self,
    ) -> impl FnOnce(&str) -> Option<Result<crate::history::Startup>> + Send + 'static + use<> {
        let initial = self.initial_history.clone();
        move |id| initial.take(id)
    }

    pub fn take_initial_history(&self, room_id: &str) -> Option<Result<crate::history::Startup>> {
        self.initial_history.take(room_id)
    }

    pub fn take_history_location(
        &self,
        key: &crate::chat::MessageKey,
    ) -> Option<(Option<u64>, u64)> {
        self.initial_history.take_location(key)
    }

    pub fn publish_contact(&self, address: EndpointAddr) {
        self.contact_address.send_replace(Some(address));
    }

    /// Revoke file offers tied to an updated or deleted message.
    pub fn revoke_uploads(&self, message: &str) {
        self.uploads.revoke_message(message);
    }
}
impl Drop for RoomHandle {
    fn drop(&mut self) {
        self.shutdown.send_replace(true);
    }
}
#[cfg(feature = "test-support")]
impl RoomHandle {
    pub fn stop_and_wait(&self) -> Result<()> {
        self.shutdown.send_replace(true);
        self.stopped
            .recv_timeout(std::time::Duration::from_secs(10))
            .map_err(|error| anyhow::anyhow!("Room service did not stop: {error}"))
    }
}
enum InternalRoomEvent {
    DelegationsChanged(Vec<AdmissionDelegation>),
    AccessChanged(AccessDecision),
    OwnAccessRevoked,
    InvitationUpdated,
    AdmissionRenewed,
    AdmissionRequested {
        id: String,
        member: Member,
        decision: tokio::sync::oneshot::Sender<bool>,
    },
    AdmissionFinished(String),
    Candidate {
        link: Box<connections::Candidate>,
        step: connections::LinkStep,
    },
    Received(String, usize, RoomMessage),
    Chat(String, usize, RoomMessage, mpsc::OwnedPermit<Event>),
    VideoKeyframeRequested(String, usize),
    Disconnected(
        String,
        usize,
        Option<AccessDecision>,
        Option<AdmissionDelegation>,
    ),
    Failed(Notice),
    DialFailed {
        id: String,
        attempt: connections::AttemptId,
        notice: Notice,
    },
    PreparedFiles {
        batch: PreparedBatch,
        channel: crate::chat::channels::TextChannel,
        text: String,
    },
    VerifiedFile {
        id: String,
        result: Result<(), String>,
    },
}
pub(super) fn uses_router_mapping(mode: crate::mode::EndpointMode) -> bool {
    // Fixtures run against loopback or direct LAN sockets without changing a physical router.
    !cfg!(feature = "test-support") && mode == crate::mode::EndpointMode::LocalNetwork
}

struct RoomChannels {
    resume: Option<RoomContinuation>,
    shared_endpoint: Option<super::shared_endpoint::SharedEndpoint>,
    identity_store: Arc<dyn IdentityStore>,
    history: Option<crate::history::HistoryService>,
    edits_full: std::sync::Arc<std::sync::atomic::AtomicBool>,
    #[cfg(feature = "test-support")]
    fixture_listen_only: bool,
    private_call_members: Option<std::collections::BTreeSet<iroh::PublicKey>>,
    commands: mpsc::Receiver<Command>,
    shutdown: tokio::sync::watch::Receiver<bool>,
    contact_address: tokio::sync::watch::Receiver<Option<EndpointAddr>>,
    events: mpsc::Sender<Event>,
    chat_events: event_bridge::ChatSender,
    audio: voice::VoiceQueueReceiver,
    audio_events: voice::VoiceDelivery,
    voice_route: voice::LocalVoiceRoute,
    system_audio: mpsc::Receiver<campfire_audio::desktop_capture::CapturedAudio>,
    system_audio_rejected: Arc<std::sync::atomic::AtomicU64>,
    screen: mpsc::Receiver<crate::video_wire::CapturedVideo>,
    screen_events: screens::ScreenDelivery,
    uploads: crate::files::uploads::Uploads,
    video_send_pressure: Arc<VideoSendPressure>,
}
/// Profile services used by a room session and its background worker.
pub struct RoomStorage {
    /// Dropped by the previous session once its final chat edits have settled.
    pub previous_writes: Option<standard_channel::Receiver<()>>,
    pub resume: Option<RoomContinuation>,
    pub history: Option<crate::history::HistoryService>,
    pub attachments: LocalAttachments,
    pub identity_store: Arc<dyn IdentityStore>,
}

#[cfg(feature = "test-support")]
impl RoomStorage {
    pub(crate) fn fixture(
        settings: &std::path::Path,
        history: Option<crate::history::HistoryService>,
    ) -> Self {
        Self {
            history,
            previous_writes: None,
            resume: None,
            attachments: LocalAttachments::new(settings.with_file_name("Files")),
            identity_store: crate::test_support::identity_store(),
        }
    }
}

#[cfg(feature = "test-support")]
pub fn start(
    settings: PathBuf,
    name: String,
    invite: Option<Invite>,
    mode: impl Into<crate::mode::EndpointMode>,
) -> RoomHandle {
    let storage = RoomStorage::fixture(&settings, None);
    start_with_private_members(
        settings,
        name,
        invite,
        mode.into(),
        None,
        (None, storage),
        #[cfg(feature = "test-support")]
        false,
    )
}

#[cfg(feature = "test-support")]
pub(crate) fn start_private_call(
    settings: PathBuf,
    name: String,
    members: std::collections::BTreeSet<iroh::PublicKey>,
    mode: impl Into<crate::mode::EndpointMode>,
) -> RoomHandle {
    let storage = RoomStorage::fixture(&settings, None);
    start_with_private_members(
        settings,
        name,
        None,
        mode.into(),
        Some(members),
        (None, storage),
        #[cfg(feature = "test-support")]
        false,
    )
}

pub(crate) fn start_shared(
    settings: PathBuf,
    name: String,
    invite: Option<Invite>,
    mode: impl Into<crate::mode::EndpointMode>,
    members: Option<std::collections::BTreeSet<iroh::PublicKey>>,
    shared: super::shared_endpoint::SharedEndpoint,
    storage: RoomStorage,
) -> RoomHandle {
    start_with_private_members(
        settings,
        name,
        invite,
        mode.into(),
        members,
        (Some(shared), storage),
        #[cfg(feature = "test-support")]
        false,
    )
}

#[cfg(all(target_os = "linux", target_env = "gnu"))]
mod runtime_memory {
    use std::sync::atomic::{AtomicUsize, Ordering};

    static ACTIVE_ROOMS: AtomicUsize = AtomicUsize::new(0);

    pub(super) struct RoomRuntime;

    impl RoomRuntime {
        pub(super) fn started() -> Self {
            ACTIVE_ROOMS.fetch_add(1, Ordering::Relaxed);
            Self
        }
    }

    impl Drop for RoomRuntime {
        fn drop(&mut self) {
            if ACTIVE_ROOMS.fetch_sub(1, Ordering::Relaxed) == 1 {
                // glibc keeps arenas from the QUIC workers after they exit.
                // Reclaim free pages once per group of runtimes, on the closing
                // worker after Tokio has joined its threads, never on a media tick.
                // SAFETY: malloc_trim is thread-safe and takes only a padding size.
                unsafe { libc::malloc_trim(0) };
            }
        }
    }
}

fn start_with_private_members(
    settings: PathBuf,
    name: String,
    invite: Option<Invite>,
    mode: crate::mode::EndpointMode,
    private_call_members: Option<std::collections::BTreeSet<iroh::PublicKey>>,
    (shared_endpoint, storage): (Option<super::shared_endpoint::SharedEndpoint>, RoomStorage),
    #[cfg(feature = "test-support")] fixture_listen_only: bool,
) -> RoomHandle {
    #[cfg(feature = "test-support")]
    let (stop_confirmation, stopped) = standard_channel::channel();
    let (commands, receiver) = mpsc::channel(64);
    let (shutdown, shutdown_requested) = tokio::sync::watch::channel(false);
    let (contact_address, contact_updates) = tokio::sync::watch::channel(None);
    let RoomStorage {
        previous_writes,
        resume,
        history,
        attachments,
        identity_store,
    } = storage;
    let initial_history = event_bridge::InitialHistory::default();
    let edits_full = std::sync::Arc::<std::sync::atomic::AtomicBool>::default();
    let room_edits_full = edits_full.clone();
    let event_bridge::Channels {
        control: events,
        chat: chat_events,
        output: event_receiver,
    } = event_bridge::channel(
        history.clone(),
        shutdown_requested.clone(),
        initial_history.clone(),
        previous_writes,
    );
    let chat_backlog = chat_events.backlog.clone();
    let (audio, audio_receiver) = VoiceSender::channel(8);
    let voice_route = audio.local_route();
    let event_route = voice_route.clone();
    let (audio_events, audio_event_receiver) = VoiceEvents::channel(event_route);
    let (system_audio, system_audio_receiver) = mpsc::channel(16);
    let system_audio_rejected = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let service_audio_rejected = system_audio_rejected.clone();
    #[cfg(feature = "test-support")]
    let (system_audio_events, system_audio_event_receiver) = standard_channel::sync_channel(256);
    let (screen, screen_receiver) = mpsc::channel(8);
    #[cfg(feature = "test-support")]
    let (unclaimed, screen_event_receiver) = standard_channel::sync_channel(64);
    let screen_delivery = screens::ScreenDelivery::new(
        #[cfg(feature = "test-support")]
        unclaimed,
        #[cfg(feature = "test-support")]
        system_audio_events,
    );
    let screen_events = screen_delivery.clone();
    let uploads = crate::files::uploads::Uploads::default();
    let service_uploads = uploads.clone();
    let video_send_pressure = Arc::new(VideoSendPressure::default());
    let service_video_send_pressure = video_send_pressure.clone();
    std::thread::spawn(move || {
        let result = (|| -> Result<()> {
            #[cfg(all(target_os = "linux", target_env = "gnu"))]
            let _room_runtime = runtime_memory::RoomRuntime::started();
            let runtime = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()?;
            runtime.block_on(runtime::run_room_service(
                settings,
                name,
                invite,
                mode,
                RoomChannels {
                    resume,
                    shared_endpoint,
                    identity_store,
                    history,
                    edits_full: room_edits_full,
                    #[cfg(feature = "test-support")]
                    fixture_listen_only,
                    private_call_members,
                    commands: receiver,
                    shutdown: shutdown_requested,
                    contact_address: contact_updates,
                    events: events.clone(),
                    chat_events,
                    audio: audio_receiver,
                    audio_events,
                    voice_route,
                    system_audio: system_audio_receiver,
                    system_audio_rejected: service_audio_rejected,
                    screen: screen_receiver,
                    screen_events,
                    uploads: service_uploads,
                    video_send_pressure: service_video_send_pressure,
                },
                attachments,
            ))
        })();
        if let Err(error) = result {
            let _ = events.blocking_send(Event::Status(Notice::Connection(
                Operation::Room,
                crate::errors::cause(&error),
            )));
        }
        #[cfg(feature = "test-support")]
        let _ = stop_confirmation.send(());
    });
    RoomHandle {
        #[cfg(feature = "test-support")]
        stopped,
        shutdown,
        commands,
        contact_address,
        events: event_receiver,
        initial_history,
        chat_backlog,
        edits_full,
        audio,
        audio_events: audio_event_receiver,
        system_audio,
        system_audio_rejected,
        #[cfg(feature = "test-support")]
        system_audio_events: system_audio_event_receiver,
        screen,
        screen_delivery,
        #[cfg(feature = "test-support")]
        screen_events: screen_event_receiver,
        uploads,
        video_send_pressure,
    }
}
#[cfg(feature = "test-support")]
#[doc(hidden)]
pub fn start_automatically_approved_fixture(
    settings: PathBuf,
    name: String,
    invite: Option<Invite>,
    mode: impl Into<crate::mode::EndpointMode>,
) -> RoomHandle {
    let mut handle = start(settings, name, invite, mode);
    let (events, receiver) = standard_channel::channel();
    let original = std::mem::replace(&mut handle.events, receiver);
    let commands = handle.commands.clone();
    std::thread::spawn(move || {
        while let Ok(event) = original.recv() {
            if let Event::AdmissionRequested { id, .. } = event {
                if commands
                    .blocking_send(Command::AdmissionDecision { id, allow: true })
                    .is_err()
                {
                    break;
                }
            } else if events.send(event).is_err() {
                break;
            }
        }
    });
    handle
}
