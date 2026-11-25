mod attachment_offer;
use crate::call_states::CallSignal;
use crate::chat::ChatMessage;
use crate::clock::timestamp;
use crate::contacts::normalized_display_name;
use crate::identifiers::random_id;
use crate::media::video_wire::VideoSendPressure;
use anyhow::Result;
pub(crate) use attachment_offer::RoomAttachmentOutbox;
use bytes::Bytes;
use campfire_application::chat::attachment_storage::PreparedBatch;
use campfire_infrastructure::{
    attachments::LocalAttachments,
    profile_avatar::{AvatarDigest, ProfileAvatar},
};
use iroh::{
    Endpoint, EndpointAddr,
    endpoint::{Connection, presets},
};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, mpsc as standard_channel},
};
use tokio::sync::mpsc;
mod access;
pub(crate) use access::export_profile_access;
pub(crate) use access::{AccessDecision, validate_profile_access};
mod admission;
#[cfg(test)]
mod admission_tests;
#[cfg(test)]
mod avatar_tests;
mod connections;
mod delegations;
pub(crate) use delegations::export_profile_delegations;
pub(crate) use delegations::{AdmissionDelegation, validate_profile_delegations};
mod discovery;
#[cfg(test)]
mod discovery_tests;
mod event_bridge;
#[cfg(test)]
mod fixture_activity;
#[cfg(test)]
mod invitation_tests;
mod invitations;
#[cfg(test)]
pub(crate) mod load_tests;
mod pins;
mod private_calls;
pub(crate) use pins::SharedPin;
mod profile_restore;
mod protocol;
pub(crate) use profile_restore::ProfilePolicies;
mod recent_messages;
mod runtime;
mod screens;
mod stream_viewers;
#[cfg(test)]
mod tests;
mod voice;
pub use invitations::InvitationLifetime;
use protocol::RoomMessage;
pub use protocol::{Invite, Member, Presence, default_room_name};
#[cfg(test)]
pub(crate) use protocol::{ViewerStreamDrops, ViewerStreamSample, VoiceLinkSample};
pub(crate) const MAX_VIEWER_STREAM_SAMPLES: usize = 512;
pub(crate) use voice::VoiceSubscription;
pub use voice::{VoiceEvents, VoiceSender};
pub(super) const ALPN: &[u8] = b"campfire/room/17";
const MAX_CONTROL_PACKET_BYTES: usize = 256 * 1024;

pub(crate) fn loopback_endpoint_builder() -> Result<iroh::endpoint::Builder> {
    Ok(Endpoint::builder(presets::Minimal)
        .relay_mode(iroh::RelayMode::Disabled)
        .net_report_config(iroh::endpoint::NetReportConfig::minimal())
        .portmapper_config(iroh::endpoint::PortmapperConfig::Disabled)
        .clear_ip_transports()
        .bind_addr((std::net::Ipv4Addr::LOCALHOST, 0))?)
}

#[cfg_attr(
    not(test),
    allow(
        dead_code,
        reason = "room commands are shared with the pending Iced controls"
    )
)]
pub enum Command {
    NetworkChanged,
    #[cfg(test)]
    InspectFixtureConnections(std::sync::mpsc::Sender<fixture_activity::FixtureSnapshot>),
    #[cfg(test)]
    BlockFixtureDial {
        peer: iroh::PublicKey,
        completed: std::sync::mpsc::Sender<()>,
    },
    #[cfg(test)]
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
    Presence(Presence),
    SetAvatar(Option<ProfileAvatar>),
    FetchAvatar {
        peer: String,
        digest: AvatarDigest,
    },
    FriendRequest {
        peer: String,
        profile: crate::contacts::Friend,
    },
    FriendAccepted {
        peer: String,
        request_token: String,
        profile: crate::contacts::Friend,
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
        attachment: crate::chat::attachments::Attachment,
    },
    VerifyFile(crate::chat::attachments::Attachment),
    #[cfg(test)]
    Stop,
}
#[cfg_attr(
    not(test),
    allow(
        dead_code,
        reason = "room events are retained while Iced gains their consumers"
    )
)]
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
    #[allow(dead_code, reason = "the Iced network status panel is pending")]
    LocalUdpAddress(std::net::SocketAddrV4),
    #[allow(dead_code, reason = "the Iced network status panel is pending")]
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
    ConnectionStatus(HashMap<String, crate::networking::connection_status::ConnectionStatus>),
    Message(ChatMessage),
    MessageChanged {
        author: String,
        change: crate::chat::revisions::MessageChange,
    },
    Status(String),
    FileOfferFinished {
        success: bool,
    },
    FileSaved {
        id: String,
        path: PathBuf,
    },
    DownloadStarted {
        id: String,
        progress: std::sync::Arc<crate::networking::files::progress::TransferProgress>,
    },
    FileVerified {
        id: String,
        result: Result<(), String>,
    },
    FriendRequest {
        peer: String,
        profile: crate::contacts::Friend,
    },
    FriendAccepted {
        peer: String,
        request_token: String,
        profile: crate::contacts::Friend,
    },
    Ring {
        channel: crate::voice_channels::VoiceChannel,
        #[allow(
            dead_code,
            reason = "the call invitation retains the authenticated caller"
        )]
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
#[allow(dead_code, reason = "the Iced network status panel is pending")]
pub(crate) enum PortMappingStatus {
    Pending,
    Active {
        external: std::net::SocketAddrV4,
        local: std::net::SocketAddrV4,
    },
    Unavailable(String),
}

pub struct RoomHandle {
    #[cfg(test)]
    stopped: standard_channel::Receiver<()>,
    shutdown: tokio::sync::watch::Sender<bool>,
    pub commands: mpsc::Sender<Command>,
    contact_address: tokio::sync::watch::Sender<Option<EndpointAddr>>,
    pub events: standard_channel::Receiver<Event>,
    initial_history: event_bridge::InitialHistory,
    pub audio: VoiceSender,
    pub audio_events: VoiceEvents,
    pub system_audio: mpsc::Sender<Bytes>,
    #[cfg(test)]
    pub system_audio_events: standard_channel::Receiver<(String, Bytes)>,
    pub screen: mpsc::Sender<Bytes>,
    #[cfg_attr(
        not(test),
        allow(dead_code, reason = "the Iced stream viewer is pending")
    )]
    pub(crate) screen_delivery: screens::ScreenDelivery,
    #[cfg(test)]
    pub screen_events: standard_channel::Receiver<(String, Bytes)>,
    pub(crate) uploads: crate::networking::files::uploads::Uploads,
    pub(crate) video_send_pressure: Arc<VideoSendPressure>,
}
impl RoomHandle {
    pub(crate) fn take_initial_history(
        &self,
        room_id: &str,
    ) -> Option<Result<crate::history::Startup>> {
        self.initial_history.take(room_id)
    }

    pub(crate) fn take_history_location(
        &self,
        key: &crate::chat::MessageKey,
    ) -> Option<(Option<u64>, u64)> {
        self.initial_history.take_location(key)
    }

    pub(crate) fn publish_contact(&self, address: EndpointAddr) {
        self.contact_address.send_replace(Some(address));
    }
}
impl Drop for RoomHandle {
    fn drop(&mut self) {
        self.shutdown.send_replace(true);
    }
}
#[cfg(test)]
impl RoomHandle {
    pub(crate) fn stop_and_wait(&self) -> Result<()> {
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
    InvitationUpdated(Invite),
    AdmissionRejected(String),
    AdmissionRequested {
        id: String,
        member: Member,
        decision: tokio::sync::oneshot::Sender<bool>,
    },
    AdmissionFinished(String),
    Connected {
        attempt: Option<connections::AttemptId>,
        authorization: Option<admission::Permit>,
        automatic_admission_deadline: Option<u64>,
        member: Member,
        connection: Connection,
        sender: mpsc::Sender<RoomMessage>,
        accepted: tokio::sync::oneshot::Sender<()>,
    },
    Received(String, usize, RoomMessage),
    VideoKeyframeRequested(String, usize),
    Disconnected(
        String,
        usize,
        Option<AccessDecision>,
        Option<AdmissionDelegation>,
    ),
    Failed(String, String),
    DialFailed {
        id: String,
        attempt: connections::AttemptId,
        error: String,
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
pub(super) fn uses_router_mapping(mode: crate::networking::mode::EndpointMode) -> bool {
    // Fixtures run against loopback or direct LAN sockets without changing a physical router.
    !cfg!(test) && mode == crate::networking::mode::EndpointMode::LocalNetwork
}

struct RoomChannels {
    shared_endpoint: Option<super::shared_endpoint::SharedEndpoint>,
    #[cfg(test)]
    fixture_listen_only: bool,
    private_call_members: Option<std::collections::BTreeSet<iroh::PublicKey>>,
    commands: mpsc::Receiver<Command>,
    shutdown: tokio::sync::watch::Receiver<bool>,
    contact_address: tokio::sync::watch::Receiver<Option<EndpointAddr>>,
    events: mpsc::Sender<Event>,
    audio: mpsc::Receiver<voice::QueuedVoice>,
    audio_events: voice::VoiceDelivery,
    voice_route: voice::LocalVoiceRoute,
    system_audio: mpsc::Receiver<Bytes>,
    screen: mpsc::Receiver<Bytes>,
    screen_events: screens::ScreenDelivery,
    uploads: crate::networking::files::uploads::Uploads,
    video_send_pressure: Arc<VideoSendPressure>,
}
pub(crate) struct RoomStorage {
    pub(crate) history: Option<crate::history::HistoryService>,
    pub(crate) attachments: LocalAttachments,
}

#[cfg(test)]
impl RoomStorage {
    pub(crate) fn fixture(
        settings: &std::path::Path,
        history: Option<crate::history::HistoryService>,
    ) -> Self {
        Self {
            history,
            attachments: LocalAttachments::new(settings.with_file_name("Files")),
        }
    }
}

#[cfg(test)]
pub fn start(
    settings: PathBuf,
    name: String,
    invite: Option<Invite>,
    mode: impl Into<crate::networking::mode::EndpointMode>,
) -> RoomHandle {
    let storage = RoomStorage::fixture(&settings, None);
    start_with_private_members(
        settings,
        name,
        invite,
        mode.into(),
        None,
        (None, storage),
        #[cfg(test)]
        false,
    )
}

#[cfg(test)]
pub(crate) fn start_private_call(
    settings: PathBuf,
    name: String,
    members: std::collections::BTreeSet<iroh::PublicKey>,
    mode: impl Into<crate::networking::mode::EndpointMode>,
) -> RoomHandle {
    let storage = RoomStorage::fixture(&settings, None);
    start_with_private_members(
        settings,
        name,
        None,
        mode.into(),
        Some(members),
        (None, storage),
        #[cfg(test)]
        false,
    )
}

pub(crate) fn start_shared(
    settings: PathBuf,
    name: String,
    invite: Option<Invite>,
    mode: impl Into<crate::networking::mode::EndpointMode>,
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
        #[cfg(test)]
        false,
    )
}

fn start_with_private_members(
    settings: PathBuf,
    name: String,
    invite: Option<Invite>,
    mode: crate::networking::mode::EndpointMode,
    private_call_members: Option<std::collections::BTreeSet<iroh::PublicKey>>,
    (shared_endpoint, storage): (Option<super::shared_endpoint::SharedEndpoint>, RoomStorage),
    #[cfg(test)] fixture_listen_only: bool,
) -> RoomHandle {
    #[cfg(test)]
    let (stop_confirmation, stopped) = standard_channel::channel();
    let (commands, receiver) = mpsc::channel(64);
    let (shutdown, shutdown_requested) = tokio::sync::watch::channel(false);
    let (contact_address, contact_updates) = tokio::sync::watch::channel(None);
    let RoomStorage {
        history,
        attachments,
    } = storage;
    let initial_history = event_bridge::InitialHistory::default();
    let (events, event_receiver) =
        event_bridge::channel(history, shutdown_requested.clone(), initial_history.clone());
    let (audio, audio_receiver) = VoiceSender::channel(8);
    let voice_route = audio.local_route();
    let event_route = voice_route.clone();
    let (audio_events, audio_event_receiver) = VoiceEvents::channel(event_route);
    let (system_audio, system_audio_receiver) = mpsc::channel(16);
    #[cfg(test)]
    let (system_audio_events, system_audio_event_receiver) = standard_channel::sync_channel(256);
    let (screen, screen_receiver) = mpsc::channel(8);
    #[cfg(test)]
    let (unclaimed, screen_event_receiver) = standard_channel::sync_channel(64);
    let screen_delivery = screens::ScreenDelivery::new(
        #[cfg(test)]
        unclaimed,
        #[cfg(test)]
        system_audio_events,
    );
    let screen_events = screen_delivery.clone();
    let uploads = crate::networking::files::uploads::Uploads::default();
    let service_uploads = uploads.clone();
    let video_send_pressure = Arc::new(VideoSendPressure::default());
    let service_video_send_pressure = video_send_pressure.clone();
    std::thread::spawn(move || {
        let result = (|| -> Result<()> {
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
                    shared_endpoint,
                    #[cfg(test)]
                    fixture_listen_only,
                    private_call_members,
                    commands: receiver,
                    shutdown: shutdown_requested,
                    contact_address: contact_updates,
                    events: events.clone(),
                    audio: audio_receiver,
                    audio_events,
                    voice_route,
                    system_audio: system_audio_receiver,
                    screen: screen_receiver,
                    screen_events,
                    uploads: service_uploads,
                    video_send_pressure: service_video_send_pressure,
                },
                attachments,
            ))
        })();
        if let Err(error) = result {
            let _ = events.blocking_send(Event::Status(format!(
                "Ошибка сети: {}",
                crate::networking::errors::message(&error)
            )));
        }
        #[cfg(test)]
        let _ = stop_confirmation.send(());
    });
    RoomHandle {
        #[cfg(test)]
        stopped,
        shutdown,
        commands,
        contact_address,
        events: event_receiver,
        initial_history,
        audio,
        audio_events: audio_event_receiver,
        system_audio,
        #[cfg(test)]
        system_audio_events: system_audio_event_receiver,
        screen,
        screen_delivery,
        #[cfg(test)]
        screen_events: screen_event_receiver,
        uploads,
        video_send_pressure,
    }
}
#[cfg(test)]
pub(crate) fn start_automatically_approved_fixture(
    settings: PathBuf,
    name: String,
    invite: Option<Invite>,
    mode: impl Into<crate::networking::mode::EndpointMode>,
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
