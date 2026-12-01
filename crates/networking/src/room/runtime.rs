use super::connections::{PendingConnections, broadcast_roster, establish_connection};
use super::discovery::{DialRoutes, PeerDirectory};
use super::protocol::RoomMessage;
use super::voice;
use super::{
    ALPN, Command, Event, InternalRoomEvent, Invite, Member, Presence, RoomChannels, random_id,
    timestamp,
};
use crate::call_states::{CallOutcome, CallSignal};
use crate::chat::{ChatMessage, MAX_CHAT_MESSAGE_BYTES};
use anyhow::{Context, Result};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use campfire_application::chat::attachment_storage::{
    DownloadStorage, LocalCopies, OutgoingAttachments,
};
use campfire_application::network_settings::upnp::{MappingFailure, MappingReason};
use campfire_application::room::admission::AdmissionFailure;
use campfire_application::room::notice::{Delivery, Notice, Operation};
use campfire_application::session::Identity;
use campfire_infrastructure::profile_avatar::ProfileAvatar;
use iroh::{
    Endpoint,
    endpoint::{Connection, Side},
};
use std::{
    collections::{BTreeMap, HashSet},
    path::PathBuf,
    time::Duration,
};
use tokio::sync::mpsc;

type ConnectedPeers = BTreeMap<String, (Member, Connection, mpsc::Sender<RoomMessage>)>;
const MAX_PENDING_INCOMING_ROOM_CONNECTIONS: usize = 64;
const INCOMING_ROOM_TRANSPORT_TIMEOUT: Duration = Duration::from_secs(12);

fn queue_access_updates(sender: mpsc::Sender<RoomMessage>, decisions: Vec<super::AccessDecision>) {
    tokio::spawn(async move {
        for decision in decisions {
            if sender
                .send(RoomMessage::AccessDecision(decision))
                .await
                .is_err()
            {
                break;
            }
        }
    });
}
fn broadcast_access(peers: &ConnectedPeers, decision: &super::AccessDecision) {
    for (_, _, sender) in peers.values() {
        queue_access_updates(sender.clone(), vec![decision.clone()]);
    }
}
async fn enforce_access(
    admission: &super::admission::Admission,
    peers: &ConnectedPeers,
    voice_gates: &mut voice::PeerVoiceGates,
    own: iroh::PublicKey,
    access_recovery: &super::access::SelfAccessRecovery,
    events: &mpsc::Sender<Event>,
) -> bool {
    for (id, (member, connection, _)) in peers {
        if let Some(decision) = admission.access.decision(member.address.id)
            && decision.revoked
        {
            voice_gates.remove(id);
            if super::access::close_revoked(connection, &decision).is_err() {
                connection.close(0u32.into(), b"access revoked");
            }
        }
    }
    let _ = events
        .send(Event::MemberAccess(admission.access.all()))
        .await;
    if admission.access.is_revoked(own) && !access_recovery.waiting(std::time::Instant::now()) {
        let _ = events.send(Event::AccessRevoked).await;
        true
    } else {
        false
    }
}

fn close_invalid_authority(
    admission: &super::admission::Admission,
    connection: &Connection,
    member: iroh::PublicKey,
    permit: &super::admission::Permit,
) {
    let issuer = permit.delegated_by().unwrap_or(member);
    if let Some(decision) = admission
        .access
        .decision(member)
        .filter(|decision| decision.revoked)
        .or_else(|| {
            admission
                .access
                .decision(issuer)
                .filter(|decision| decision.revoked)
        })
        && super::access::close_revoked(connection, &decision).is_ok()
    {
        return;
    }
    if let Some(decision) = admission.delegations.decision(issuer)
        && super::delegations::close_revoked(connection, &decision).is_ok()
    {
        return;
    }
    connection.close(0u32.into(), b"admission authority revoked");
}
async fn enforce_delegations(
    admission: &super::admission::Admission,
    peers: &ConnectedPeers,
    authorizations: &BTreeMap<String, super::admission::Permit>,
    voice_gates: &mut voice::PeerVoiceGates,
    events: &mpsc::Sender<Event>,
) {
    let permit_update = admission.refresh_own_permit();
    for (id, (member, connection, _)) in peers {
        if let Some(permit) = authorizations.get(id)
            && admission
                .ensure_active_authority(permit, member.address.id)
                .is_err()
        {
            voice_gates.remove(id);
            close_invalid_authority(admission, connection, member.address.id, permit);
        }
    }
    let _ = events
        .send(Event::AdmissionDelegations(admission.delegations.all()))
        .await;
    if let Err(error) = permit_update {
        let _ = events.send(Event::Status(policy_notice(&error))).await;
    }
}
fn policy_notice(error: &anyhow::Error) -> Notice {
    error
        .downcast_ref::<AdmissionFailure>()
        .map_or(Notice::SettingsSaveFailed, |reason| {
            Notice::Admission(*reason)
        })
}

fn room_members(own: &Member, peers: &ConnectedPeers) -> Vec<Member> {
    std::iter::once(own)
        .chain(peers.values().map(|(member, _, _)| member))
        .cloned()
        .collect()
}

fn send_own_presence(own: &Member, peers: &ConnectedPeers) -> bool {
    let mut retry = false;
    for (_, _, sender) in peers.values() {
        retry |= matches!(
            sender.try_send(RoomMessage::Presence(own.presence.clone())),
            Err(mpsc::error::TrySendError::Full(_))
        );
    }
    retry
}

fn contact_needs_retry(sender: &mpsc::Sender<RoomMessage>, address: &iroh::EndpointAddr) -> bool {
    matches!(
        sender.try_send(RoomMessage::Contact(address.clone())),
        Err(mpsc::error::TrySendError::Full(_))
    )
}

fn watch_update_needs_retry(peers: &ConnectedPeers, peer: &str, enabled: bool) -> bool {
    peers.get(peer).is_some_and(|(_, _, sender)| {
        matches!(
            sender.try_send(RoomMessage::Watch(enabled)),
            Err(mpsc::error::TrySendError::Full(_))
        )
    })
}

struct ActiveDownload {
    progress: std::sync::Arc<crate::files::progress::TransferProgress>,
    worker: tokio::task::JoinHandle<()>,
}

fn event_uses_active_connection(event: &InternalRoomEvent, peers: &ConnectedPeers) -> bool {
    match event {
        InternalRoomEvent::Received(id, connection_id, _)
        | InternalRoomEvent::VideoKeyframeRequested(id, connection_id) => {
            peers.get(id).is_some_and(|(_, connection, _)| {
                connection.stable_id() == *connection_id && connection.close_reason().is_none()
            })
        }
        _ => true,
    }
}

fn acknowledge_candidate(
    candidate: &Connection,
    current: Option<&Connection>,
    accepted: tokio::sync::oneshot::Sender<()>,
) -> bool {
    if accepted.send(()).is_err() {
        candidate.close(0u32.into(), b"setup cancelled");
        return false;
    }
    if let Some(current) = current {
        current.close(0u32.into(), b"preferred link available");
    }
    true
}

struct DiscoveryConnector<'a> {
    endpoint: &'a Endpoint,
    own: &'a Member,
    internal: &'a mpsc::Sender<InternalRoomEvent>,
    admission: &'a std::sync::Arc<super::admission::Admission>,
    recovering_creator: bool,
}
impl DiscoveryConnector<'_> {
    fn connect_missing(
        &self,
        directory: &mut PeerDirectory,
        peers: &ConnectedPeers,
        connecting: &mut PendingConnections,
        rejected: &HashSet<String>,
        failed_peer: Option<&str>,
    ) {
        let host = self.admission.invitation().host.id;
        let host_id = host.to_string();
        let creator = self.endpoint.id() == host;
        let routes = match creator {
            true if self.recovering_creator => DialRoutes::Confirmed,
            false
                if self.admission.own_permit().is_some()
                    || self.admission.invitation().validity.automatic_admission =>
            {
                if peers.contains_key(&host_id) {
                    DialRoutes::KnownWithReverseFallback
                } else {
                    DialRoutes::Known
                }
            }
            _ => return,
        };
        let candidates = directory.pending(
            routes,
            |key| {
                let id = key.to_string();
                id != host_id
                    && failed_peer != Some(id.as_str())
                    && !peers.contains_key(&id)
                    && !connecting.contains(&id)
                    && !rejected.contains(&id)
                    && !self.admission.access.is_revoked(*key)
                    && (!creator || self.admission.has_approved(key))
            },
            8usize.saturating_sub(connecting.len()),
        );
        for address in candidates {
            connecting.connect(
                self.endpoint.clone(),
                address,
                super::connections::Handshake {
                    member: self.own.clone(),
                },
                self.internal.clone(),
                self.admission.clone(),
            );
        }
    }
}

fn attach_participant_routes(invitation: &mut Invite, own: &Member, peers: &ConnectedPeers) {
    invitation.include_participants(
        std::iter::once(own)
            .chain(peers.values().map(|(member, _, _)| member))
            .map(|member| &member.address),
    );
}

fn prefer_replacement(own_id: &str, remote_id: &str, current: Side, candidate: Side) -> bool {
    let preferred = if own_id > remote_id {
        Side::Client
    } else {
        Side::Server
    };
    current != preferred && candidate == preferred
}
fn coordinates_discovery(own_id: &str, host_id: &str, peers: &ConnectedPeers) -> bool {
    own_id == host_id
        || (!peers.contains_key(host_id) && peers.keys().all(|peer| own_id < peer.as_str()))
}
pub(super) async fn run_room_service(
    settings: PathBuf,
    name: String,
    initial: Option<Invite>,
    mode: crate::mode::EndpointMode,
    channels: RoomChannels,
    attachment_files: impl OutgoingAttachments + DownloadStorage + LocalCopies + Clone + 'static,
) -> Result<()> {
    let RoomChannels {
        shared_endpoint,
        identity_store,
        history,
        #[cfg(feature = "test-support")]
        fixture_listen_only,
        private_call_members,
        mut commands,
        mut shutdown,
        mut contact_address,
        events,
        audio,
        audio_events,
        voice_route,
        system_audio,
        screen,
        screen_events,
        uploads,
        video_send_pressure,
    } = channels;
    let mut voice_changes = voice_route.subscribe();
    use crate::shared_endpoint::IncomingConnection;
    let mut incoming_room = None;
    let mut shared_mapping = None;
    let endpoint = if let Some(mut shared_endpoint) = shared_endpoint {
        let Some((binding, incoming)) = shared_endpoint.open_room(&mut shutdown).await? else {
            return Ok(());
        };
        incoming_room = Some(incoming);
        shared_mapping = Some(binding.mapping);
        binding.endpoint
    } else {
        let secret_key = identity_store
            .load_or_create(&settings, Identity::Room)
            .map(|seed| iroh::SecretKey::from_bytes(&seed))
            .map_err(anyhow::Error::from_boxed)?;
        crate::binding::bind_profile_endpoint(
            &settings,
            secret_key,
            ALPN,
            mode,
            crate::binding::ServiceKind::Room,
        )
        .await?
    };
    let secret_key = endpoint.secret_key().clone();
    #[cfg(feature = "test-support")]
    crate::load_profile::register_endpoint(&endpoint);
    #[cfg(feature = "test-support")]
    let _transport_endpoint_sampler =
        crate::voice_timing_fixture::transport::watch_endpoint(endpoint.clone());
    let mut own = Member {
        structured_calls: true,
        name: name.chars().take(40).collect(),
        address: endpoint.addr(),
        presence: Presence::default(),
        contact: None,
    };
    own.presence.set_voice_route(voice_route.current());
    let own_id = endpoint.id().to_string();
    let is_host = initial
        .as_ref()
        .is_none_or(|peer_index| peer_index.host.id == endpoint.id());
    let mut recovering_creator = is_host
        && initial
            .as_ref()
            .is_some_and(|saved| saved.host != own.address);
    let mut invite = match initial {
        Some(invite) => invite,
        None => match private_call_members {
            Some(members) => Invite::create_private_call(
                endpoint.addr(),
                URL_SAFE_NO_PAD.encode(rand::random::<[u8; 32]>()),
                &secret_key,
                members,
            )?,
            None => Invite::create(
                endpoint.addr(),
                URL_SAFE_NO_PAD.encode(rand::random::<[u8; 32]>()),
                &secret_key,
            )?,
        },
    };
    if is_host {
        invite.host = own.address.clone();
    }
    invite.ensure_private_call_member(endpoint.id())?;
    let admission = std::sync::Arc::new(super::admission::Admission::load(
        &settings,
        invite.clone(),
        secret_key.clone(),
    )?);
    let mut shared_pins = super::pins::SharedPins::load(&settings, &invite)?;
    // A cached denial still allows an authenticated handshake to learn a newer restoration.
    // No connection is activated while the effective decision remains revoked.
    let mut access_recovery = super::access::SelfAccessRecovery::new(std::time::Instant::now());
    let mut pending_admissions: std::collections::HashMap<
        String,
        (String, tokio::sync::oneshot::Sender<bool>),
    > = std::collections::HashMap::new();
    let mut directory = PeerDirectory::load(&settings, invite.room_id(), endpoint.id())?;
    if let Some(notice) = directory.notice() {
        let _ = events.send(Event::Status(notice)).await;
    }
    let (internal, mut incoming) = mpsc::channel(256);
    let incoming_slots = std::sync::Arc::new(tokio::sync::Semaphore::new(
        MAX_PENDING_INCOMING_ROOM_CONNECTIONS,
    ));
    let mut peers = ConnectedPeers::new();
    #[cfg(feature = "test-support")]
    let mut voice_trace_routes = BTreeMap::new();
    let mut active_authorizations = BTreeMap::<String, super::admission::Permit>::new();
    let mut voice_gates = voice::PeerVoiceGates::default();
    let voice_egress = voice::VoiceEgress::default();
    let screen_egress = super::screens::ScreenEgress::default();
    let mut connection_samplers =
        BTreeMap::<String, crate::connection_status::ConnectionSampler>::new();
    let mut connecting = PendingConnections::default();
    #[cfg(feature = "test-support")]
    {
        connecting.fixture_listen_only = fixture_listen_only;
    }
    #[cfg(feature = "test-support")]
    let mut fixture_incoming = 0u64;
    #[cfg(feature = "test-support")]
    let mut fixture_last_incoming = None;
    let mut rejected = HashSet::new();
    let mut recent_messages = super::recent_messages::RecentMessages::default();
    let registry = crate::files::Registry::default();
    let mut viewers = BTreeMap::new();
    let mut pending_watch_updates = BTreeMap::<String, bool>::new();
    let mut presence_needs_retry = false;
    let mut pending_contacts = HashSet::new();
    let mut downloads: std::collections::HashMap<String, ActiveDownload> =
        std::collections::HashMap::new();
    let mut verifications: std::collections::HashMap<String, tokio::task::JoinHandle<()>> =
        std::collections::HashMap::new();
    let verification_slots = std::sync::Arc::new(tokio::sync::Semaphore::new(2));
    let restored_files = attachment_files.clone();
    let restored_room = invite.room_id();
    let restored_author = own_id.clone();
    let chats = settings
        .parent()
        .context("Не найдена DataCampfire")?
        .join("Chats");
    let published = tokio::task::spawn_blocking(move || {
        let fallback;
        let archive = match history.as_deref() {
            Some(history) => history,
            None => {
                fallback = crate::history::new_storage(chats);
                &fallback
            }
        };
        crate::files::published_snapshots(
            &restored_files,
            archive,
            &restored_room,
            &restored_author,
        )
    })
    .await?;
    match published {
        Ok(published) => {
            for (message, attachments) in published.messages {
                uploads.publish(message, attachments);
            }
            *registry.write().await = published.files;
        }
        Err(error) => eprintln!("outgoing room attachments: {error:#}"),
    }
    if !is_host {
        connecting.connect(
            endpoint.clone(),
            invite.host.clone(),
            super::connections::Handshake {
                member: own.clone(),
            },
            internal.clone(),
            admission.clone(),
        );
    }
    if invite.validity.automatic_admission {
        directory.observe_roster(
            invite
                .admission_seed
                .iter()
                .chain(&invite.participant_routes)
                .cloned(),
        );
    } else if let Some(seed) = &invite.admission_seed
        && seed.id != endpoint.id()
        && seed.id != invite.host.id
    {
        connecting.connect(
            endpoint.clone(),
            seed.clone(),
            super::connections::Handshake {
                member: own.clone(),
            },
            internal.clone(),
            admission.clone(),
        );
    }
    DiscoveryConnector {
        endpoint: &endpoint,
        own: &own,
        internal: &internal,
        admission: &admission,
        recovering_creator,
    }
    .connect_missing(&mut directory, &peers, &mut connecting, &rejected, None);
    let mapping_enabled = shared_mapping.is_none() && super::uses_router_mapping(mode);
    if let Some(mapping) = &mut shared_mapping
        && let Some(status) = mapping.borrow_and_update().clone()
    {
        let _ = events.send(Event::RouterMapping(status)).await;
    }
    if mapping_enabled {
        let _ = events
            .send(Event::RouterMapping(super::PortMappingStatus::Pending))
            .await;
    }
    let _ = events
        .send(Event::Ready {
            invite: invite.clone(),
            own_id: own_id.clone(),
        })
        .await;
    let local_socket = crate::shared_endpoint::local_ipv4(&endpoint);
    if let Some(socket) = local_socket {
        let _ = events.send(Event::LocalUdpAddress(socket)).await;
    }
    let mut router_mapping = if mapping_enabled {
        match local_socket {
            Some(socket) => Some(super::super::router_mapping::RouterMapping::start(
                endpoint.clone(),
                socket.port(),
                &settings,
            )),
            None => {
                let _ = events
                    .send(Event::RouterMapping(super::PortMappingStatus::Unavailable(
                        MappingFailure::Open(MappingReason::NoIpv4Socket),
                    )))
                    .await;
                None
            }
        }
    } else {
        None
    };
    let _ = events.send(Event::Members(vec![own.clone()])).await;
    let _ = events
        .send(Event::AdmissionDelegations(admission.delegations.all()))
        .await;
    let _ = events.send(Event::SharedPins(shared_pins.all())).await;
    let access_decisions = admission.access.all();
    if !access_decisions.is_empty() {
        let _ = events.send(Event::MemberAccess(access_decisions)).await;
    }
    if !is_host {
        let status = if invite.validity.automatic_admission && admission.own_permit().is_none() {
            Notice::WaitingForMembers
        } else if admission.own_permit().is_some() {
            Notice::Reconnecting
        } else {
            Notice::AwaitingAdmission
        };
        let _ = events.send(Event::Status(status)).await;
    }
    let mut refresh = tokio::time::interval(Duration::from_secs(4));
    let mut own_avatar: Option<ProfileAvatar> = None;
    let mut connection_status_tick = tokio::time::interval(Duration::from_secs(1));
    connection_status_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let outgoing_voice = tokio::spawn(voice_egress.clone().run(
        audio,
        voice_route.clone(),
        shutdown.clone(),
        admission.clone(),
        endpoint.id(),
    ));
    let outgoing_screen_audio = tokio::spawn(super::screens::run_output(
        system_audio,
        shutdown.clone(),
        {
            let screen_egress = screen_egress.clone();
            let admission = admission.clone();
            let own_id = endpoint.id();
            move |packet| {
                if !admission.access.is_revoked(own_id) {
                    screen_egress.send_audio(&packet);
                }
            }
        },
    ));
    let outgoing_screen_video =
        tokio::spawn(super::screens::run_output(screen, shutdown.clone(), {
            let screen_egress = screen_egress.clone();
            let screen_events = screen_events.clone();
            let admission = admission.clone();
            let own_key = endpoint.id();
            let own_id = own_id.clone();
            move |frame| {
                if !admission.access.is_revoked(own_key) {
                    screen_egress.send_video(&frame);
                    screen_events.deliver(&own_id, frame);
                }
            }
        }));
    loop {
        tokio::select! {
            _ = shutdown.changed() => break,
            changed = contact_address.changed() => {
                if changed.is_err() { break; }
                own.contact = contact_address.borrow_and_update().clone();
                if let Some(address) = &own.contact {
                    pending_contacts.clear();
                    for (id, (_, _, sender)) in &peers {
                        if contact_needs_retry(sender, address) {
                            pending_contacts.insert(id.clone());
                        }
                    }
                }
            }
            changed = voice_changes.changed() => {
                if changed.is_err() { break; }
                own.presence.set_voice_route(*voice_changes.borrow_and_update());
                presence_needs_retry = send_own_presence(&own, &peers);
                let _ = events.send(Event::Members(room_members(&own, &peers))).await;
            }
            _ = connection_status_tick.tick() => {
                if admission.access.is_revoked(own.address.id) && !access_recovery.waiting(std::time::Instant::now()) {
                    let _ = events.send(Event::AccessRevoked).await; break;
                }
                if !admission.can_approve() {
                    for (id, (_, decision)) in std::mem::take(&mut pending_admissions) {
                        let _ = decision.send(false);
                        let _ = events.send(Event::AdmissionFinished(id)).await;
                    }
                }
                pending_watch_updates.retain(|peer, enabled| {
                    watch_update_needs_retry(&peers, peer, *enabled)
                });
                if let Some(address) = &own.contact {
                    pending_contacts.retain(|id| peers.get(id).is_some_and(|(_, _, sender)| contact_needs_retry(sender, address)));
                }
                if presence_needs_retry {
                    presence_needs_retry = send_own_presence(&own, &peers);
                }
                if let Err(error) = admission.refresh_own_permit() { let _ = events.send(Event::Status(policy_notice(&error))).await; }
                connection_samplers.retain(|id, _| peers.contains_key(id));
                let status = peers.iter().map(|(id, (_, connection, _))| {
                    (id.clone(), connection_samplers.entry(id.clone()).or_default().sample(connection))
                }).collect();
                let _ = events.send(Event::ConnectionStatus(status)).await;
            }
            command = commands.recv() => match command {
                Some(Command::CreateInvitation(lifetime)) => {
                    let result = admission.create_invitation(lifetime, endpoint.addr())
                        .and_then(|mut updated| {
                            attach_participant_routes(&mut updated, &own, &peers);
                            admission.remember_invitation(updated.clone())?;
                            Ok(updated)
                        });
                    match result {
                        Ok(updated) => {
                            invite = updated;
                            for (_, _, sender) in peers.values() { let _ = sender.try_send(RoomMessage::InvitationUpdated(invite.clone())); }
                            let _ = events.send(Event::InvitationUpdated(invite.clone())).await;
                        }
                        Err(error) => { let _ = events.send(Event::Status(policy_notice(&error))).await; }
                    }
                }
                Some(Command::AdmissionDecision { id, allow }) => {
                    if let Some((_, decision)) = pending_admissions.remove(&id) { let _ = decision.send(allow); }
                }
                Some(Command::Text { channel, mut text, media, reply_to }) => {
                    if text.len() > MAX_CHAT_MESSAGE_BYTES {
                        let _ = events.send(Event::Status(Notice::MessageTooLong)).await;
                        continue;
                    }
                    if text.trim().is_empty() {
                        let Some(media) = &media else { continue };
                        text = crate::chat::media::legacy_fallback(media);
                    }
                    let message = ChatMessage {
                        attachments: Vec::new(),
                        image_previews: Default::default(),
                        channel,
                        revision: None,
                        id: random_id(),
                        author: own_id.clone(),
                        name: own.name.clone(),
                        text,
                        timestamp: timestamp(),
                        attachment: None,
                        media,
                        reply_to: reply_to.filter(|reference| reference.is_valid()),
                    };
                    recent_messages.remember(&message, peers.keys());
                    for (_, _, sender) in peers.values() {
                        if sender.try_send(RoomMessage::Text(message.clone())).is_err() {
                            let _ = events.send(Event::Status(
                                Notice::QueueFull(Delivery::Message),
                            )).await;
                        }
                    }
                    let _ = events.send(Event::Message(message)).await;
                }
                Some(Command::ChangeMessage(change)) => {
                    if change.validate().is_err() {
                        let _ = events.send(Event::Status(Notice::InvalidRevision)).await;
                        continue;
                    }
                    recent_messages.apply_change(&own_id, &change);
                    if matches!(change.operation, crate::chat::revisions::MessageOperation::Delete) {
                        uploads.revoke_message(&change.message_id);
                    }
                    for (_, _, sender) in peers.values() {
                        if sender.try_send(RoomMessage::ChangeMessage(change.clone())).is_err() {
                            let _ = events.send(Event::Status(Notice::QueueFull(Delivery::Revision))).await;
                        }
                    }
                    let _ = events.send(Event::MessageChanged { author: own_id.clone(), change }).await;
                }
                Some(Command::Reaction(change)) => {
                    if !change.is_valid(crate::chat::reactions::valid_reaction_author) {
                        let _ = events.send(Event::Status(Notice::InvalidReaction)).await;
                        continue;
                    }
                    for (_, _, sender) in peers.values() {
                        if sender.try_send(RoomMessage::Reaction(change.clone())).is_err() {
                            let _ = events.send(Event::Status(Notice::QueueFull(Delivery::Reaction))).await;
                        }
                    }
                    let _ = events.send(Event::Reaction { actor: own_id.clone(), change }).await;
                }
                Some(Command::OfferFiles { paths, clipboard_images, channel, text }) => {
                    if text.len() > MAX_CHAT_MESSAGE_BYTES {
                        let _ = events.send(Event::Status(Notice::MessageTooLong)).await;
                        let _ = events.send(Event::FileOfferFinished { success: false }).await;
                        continue;
                    }
                    let attachment_files = attachment_files.clone();
                    let sender = internal.clone();
                    let events = events.clone();
                    tokio::spawn(async move {
                        match attachment_files.prepare_batch(paths, clipboard_images).await {
                            Ok(batch) => {
                                let _ = sender.send(InternalRoomEvent::PreparedFiles { batch, channel, text }).await;
                            }
                            Err(_) => {
                                let _ = events.send(Event::Status(Notice::FilesNotSent)).await;
                                let _ = events.send(Event::FileOfferFinished { success: false }).await;
                            }
                        }
                    });
                }
                Some(Command::Watch { peer, enabled }) => {
                    if watch_update_needs_retry(&peers, &peer, enabled) {
                        pending_watch_updates.insert(peer, enabled);
                    } else {
                        pending_watch_updates.remove(&peer);
                    }
                }
                Some(Command::RequestVideoKeyframe(peer)) => {
                    if let Some((_, connection, _)) = peers.get(&peer) {
                        let _ = connection.send_datagram(bytes::Bytes::from_static(crate::video_wire::KEYFRAME_REQUEST));
                    }
                }
                Some(Command::Presence(mut presence)) => {
                    presence.set_voice_route(voice_route.current());
                    presence.profile = presence.profile.in_shared_room();
                    presence.avatar_digest = own.presence.avatar_digest;
                    presence.display_name = presence.display_name.as_deref().and_then(super::normalized_display_name);
                    if let Some(name) = &presence.display_name {
                        own.name.clone_from(name);
                    }
                    if own.presence.sharing && !presence.sharing {
                        viewers.clear();
                        screen_egress.clear_viewers();
                        video_send_pressure.set_viewers(0);
                    }
                    presence.update_stream_viewers(viewers.values().copied());
                    own.presence = presence;
                    presence_needs_retry = send_own_presence(&own, &peers);
                    let _ = events.send(Event::Members(room_members(&own, &peers))).await;
                }
                Some(Command::SetAvatar(avatar)) => {
                    let digest = avatar.as_ref().map(ProfileAvatar::digest);
                    if own.presence.avatar_digest != digest {
                        own_avatar = avatar;
                        own.presence.avatar_digest = digest;
                        presence_needs_retry = send_own_presence(&own, &peers);
                        let _ = events.send(Event::Members(room_members(&own, &peers))).await;
                    }
                }
                Some(Command::FetchAvatar { peer, digest }) => {
                    if let Some((member, _, sender)) = peers.get(&peer)
                        && member.presence.avatar_digest == Some(digest)
                    {
                        let _ = sender.try_send(RoomMessage::RequestAvatar(digest));
                    }
                }
                Some(Command::FriendRequest { peer, profile }) => {
                    if let Some((_, _, sender)) = peers.get(&peer) {
                        let _ = sender.try_send(RoomMessage::FriendRequest(profile));
                    }
                }
                Some(Command::FriendAccepted { peer, request_token, profile }) => {
                    if let Some((_, _, sender)) = peers.get(&peer) {
                        let _ = sender.try_send(RoomMessage::FriendAccepted { request_token, profile });
                    }
                }
                Some(Command::FriendDeclined { peer, request_token }) => {
                    if let Some((_, _, sender)) = peers.get(&peer) {
                        let _ = sender.try_send(RoomMessage::FriendDeclined(request_token));
                    }
                }
                Some(Command::FriendCancelled { peer, request_token }) => {
                    if let Some((_, _, sender)) = peers.get(&peer) {
                        let _ = sender.try_send(RoomMessage::FriendCancelled(request_token));
                    }
                }
                Some(Command::FriendDecisionAck { peer, request_token }) => {
                    if let Some((_, _, sender)) = peers.get(&peer) {
                        let _ = sender.try_send(RoomMessage::FriendDecisionAck(request_token));
                    }
                }
                Some(Command::Ring { call_id, recipients, channel }) => {
                    if !(CallSignal {
                        call_id: call_id.clone(),
                        outcome: CallOutcome::Ringing,
                    }).is_valid() {
                        continue;
                    }
                    let mut targets = Vec::new();
                    let mut eligible = 0;
                    for (member, _, sender) in peers.values() {
                        if member.presence.voice || recipients.as_ref().is_some_and(|selected| !selected.contains(&member.address.id.to_string())) {
                            continue;
                        }
                        eligible += 1;
                        let message = if member.structured_calls {
                            RoomMessage::CallInChannel { signal: CallSignal {
                                call_id: call_id.clone(),
                                outcome: CallOutcome::Ringing,
                            }, channel }
                        } else if channel == crate::voice_channels::VoiceChannel::General {
                            RoomMessage::Ring
                        } else {
                            continue;
                        };
                        if sender.try_send(message).is_ok() {
                            targets.push(member.clone());
                        }
                    }
                    if !targets.is_empty() {
                        let _ = events.send(Event::OutgoingRoomCall { call_id, targets }).await;
                    } else {
                        let _ = events.send(Event::OutgoingRoomCall { call_id, targets }).await;
                        let message = if eligible > 0 {
                            Notice::RingFailed
                        } else if recipients.is_some() {
                            Notice::RecipientsUnavailable
                        } else if peers.is_empty() {
                            Notice::NoOtherMembers
                        } else {
                            Notice::EveryoneInCall
                        };
                        let _ = events.send(Event::Status(message)).await;
                    }
                }
                Some(Command::CallSignal { peer, signal }) => {
                    if signal.is_valid()
                        && let Some((member, _, sender)) = peers.get(&peer)
                        && member.structured_calls
                    {
                        let _ = sender.try_send(RoomMessage::CallSignal(signal));
                    }
                }
                Some(Command::Download { peer, attachment }) => {
                    downloads.retain(|_, download| !download.worker.is_finished());
                    if let Some(download) = downloads.get(&attachment.id) {
                        let _ = events.send(Event::DownloadStarted { id: attachment.id, progress: download.progress.clone() }).await;
                        continue;
                    }
                    let progress = std::sync::Arc::new(crate::files::progress::TransferProgress::new(attachment.size));
                    let _ = events.send(Event::DownloadStarted { id: attachment.id.clone(), progress: progress.clone() }).await;
                    if let Some((_, connection, _)) = peers.get(&peer) {
                        let connection = connection.clone();
                        let attachment_files = attachment_files.clone();
                        let events = events.clone();
                        let transfer_progress = progress.clone();
                        let id = attachment.id.clone();
                        let worker = tokio::spawn(async move {
                            let id = attachment.id.clone();
                            match crate::files::download(connection, attachment, &attachment_files, transfer_progress.clone()).await {
                                Ok(path) => {
                                    let _ = events.send(Event::FileSaved { id, path }).await;
                                }
                                Err(_) => {
                                    let status = if transfer_progress.is_cancelled() {
                                        Notice::DownloadCancelled
                                    } else {
                                        Notice::DownloadFailed
                                    };
                                    let _ = events.send(Event::Status(status)).await;
                                }
                            }
                        });
                        downloads.insert(id, ActiveDownload { progress, worker });
                    } else {
                        progress.fail(&anyhow::anyhow!("Отправитель файла сейчас не в сети"));
                        let _ =
                            events.send(Event::Status(Notice::SenderOffline)).await;
                    }
                }
                Some(Command::VerifyFile(attachment)) => {
                    if verifications.contains_key(&attachment.id) { continue; }
                    let id = attachment.id.clone();
                    let attachment_files = attachment_files.clone();
                    let internal = internal.clone();
                    let slots = verification_slots.clone();
                    let worker = tokio::spawn(async move {
                        let result = async {
                            let _permit = slots.acquire_owned().await?;
                            attachment_files.verify_download(&attachment).await.map_err(anyhow::Error::from_boxed)
                        }.await;
                        let _ = internal.send(InternalRoomEvent::VerifiedFile { id: attachment.id,
                            result: result.map_err(|error: anyhow::Error| format!("{error:#}")) }).await;
                    });
                    verifications.insert(id, worker);
                }
                Some(Command::PrepareOrganizerInvitation) => {
                    let result = (|| -> Result<Invite> {
                        anyhow::ensure!(
                            invite.private_call_members.is_none()
                                && (invite.validity.automatic_admission || admission.can_approve()),
                            AdmissionFailure::CannotPrepareInvitation
                        );
                        let mut invitation = admission.invitation();
                        invitation.ensure_unexpired_at(timestamp())?;
                        if invitation.host.id == endpoint.id() { invitation.host = endpoint.addr(); invitation.admission_seed = None; }
                        else { invitation.admission_seed = Some(endpoint.addr()); }
                        attach_participant_routes(&mut invitation, &own, &peers);
                        invitation.validate()?;
                        Ok(invitation)
                    })();
                    match result { Ok(invitation) => { let _ = events.send(Event::InvitationUpdated(invitation)).await; },
                        Err(error) => { let _ = events.send(Event::Status(policy_notice(&error))).await; } }
                }
                Some(Command::SetAdmissionDelegation {member, may_admit}) => {
                    let name = peers.get(&member.to_string()).map(|(member, _, _)| member.name.clone())
                        .or_else(|| admission.delegations.decision(member).map(|decision| decision.name)).unwrap_or_default();
                    match admission.set_delegation(member, &name, may_admit) {
                        Ok(decision) => {
                            for (_, _, sender) in peers.values() { super::delegations::send(sender.clone(), vec![decision.clone()]); }
                            enforce_delegations(&admission, &peers, &active_authorizations, &mut voice_gates, &events).await;
                        }
                        Err(error) => { let _ = events.send(Event::Status(policy_notice(&error))).await; }
                    }
                }
                Some(Command::SetSharedPin { key, pinned }) => {
                    let success = match shared_pins.set(&secret_key, key.clone(), pinned) {
                        Ok(decision) => {
                            for (_, _, sender) in peers.values() { super::pins::send(sender.clone(), vec![decision.clone()]); }
                            let _ = events.send(Event::SharedPins(shared_pins.all())).await;
                            true
                        }
                        Err(error) => {
                            let _ = events.send(Event::Status(policy_notice(&error))).await;
                            false
                        }
                    };
                    let _ = events.send(Event::SharedPinApplied { key, pinned, success }).await;
                }
                Some(Command::SetMemberAccess { member, revoked }) => {
                    let name = peers.get(&member.to_string()).map(|(member, _, _)| member.name.clone())
                        .or_else(|| admission.access.decision(member).map(|decision| decision.name)).unwrap_or_default();
                    match admission.set_access(member, &name, revoked) {
                        Ok(decision) => {
                            broadcast_access(&peers, &decision);
                            if enforce_access(&admission, &peers, &mut voice_gates, own.address.id, &access_recovery, &events).await { break; }
                        enforce_delegations(&admission, &peers, &active_authorizations, &mut voice_gates, &events).await;
                        }
                        Err(error) => { let _ = events.send(Event::Status(policy_notice(&error))).await; }
                    }
                }
                #[cfg(feature = "test-support")]
                Some(Command::DisconnectFixturePeer { peer, completed }) => {
                    let disconnected = if let Some((_, connection, _)) = peers.get(&peer) {
                        connection.close(0u32.into(), b"fixture drops one mesh edge");
                        true
                    } else {
                        false
                    };
                    let _ = completed.send(disconnected);
                }
                #[cfg(feature = "test-support")]
                Some(Command::BlockFixtureDial { peer, completed }) => {
                    connecting.block_fixture_dial_to(peer);
                    let _ = completed.send(());
                }
                #[cfg(feature = "test-support")]
                Some(Command::RetryFixtureAdmissionOnce { peer, armed, observed }) => {
                    admission.retry_once.lock().unwrap().insert(peer, observed);
                    let _ = armed.send(());
                }
                #[cfg(feature = "test-support")]
                Some(Command::InspectFixtureConnections(reply)) => {
                    let _ = reply.send(super::fixture_activity::FixtureSnapshot {
                        runtime_id: tokio::runtime::Handle::current().id(),
                        phase: format!("members={}, approvals={}, outgoing={:?}",
                            peers.len() + 1, pending_admissions.len(), connecting.fixture_phases()),
                        socket: super::fixture_activity::SocketActivity::read(&endpoint),
                        incoming: fixture_incoming,
                        last_incoming:fixture_last_incoming.clone(),
                        bound_sockets: endpoint.bound_sockets(),
                    });
                }
                Some(Command::NetworkChanged) => {
                    connecting.cancel_all();
                    if incoming_room.is_none() {
                        endpoint.network_change().await;
                    }
                    directory.retry_after_network_change();
                    recovering_creator |= is_host;
                    refresh.reset_immediately();
                }
                #[cfg(feature = "test-support")]
                Some(Command::Stop) => break,
                None => break,
            },
            Some(incoming_connection) = IncomingConnection::next(&endpoint, &mut incoming_room) => {
                let Ok(permit) = incoming_slots.clone().try_acquire_owned() else {
                    incoming_connection.refuse();
                    continue;
                };
                #[cfg(feature = "test-support")]
                let mut incoming_trace = match &incoming_connection {
                    IncomingConnection::Dedicated(incoming) => crate::reconnect_fixture::IncomingHandshake::start(
                        endpoint.id(), incoming.remote_addr().into(),
                    ),
                    IncomingConnection::Shared(_) => None,
                };
                #[cfg(feature = "test-support")]
                let fixture_sample = match &incoming_connection {
                    IncomingConnection::Dedicated(incoming) => {
                        fixture_incoming += 1;
                        let sample = super::fixture_activity::IncomingSample::new(incoming);
                        fixture_last_incoming = Some(sample.clone());
                        sample
                    }
                    IncomingConnection::Shared(_) => super::fixture_activity::IncomingSample::default(),
                };
                let hello = super::connections::Handshake { member: own.clone() };
                let sender = internal.clone();
                let admission = admission.clone();
                tokio::spawn(async move {
                    let _permit = permit;
                    let lifetime = Duration::from_secs(140);
                    match tokio::time::timeout(lifetime, async {
                        #[cfg(feature = "test-support")]
                        let observation = super::fixture_activity::handshakes::Attempt::start(false);
                        let handshake = tokio::time::timeout(INCOMING_ROOM_TRANSPORT_TIMEOUT, incoming_connection.finish()).await?;
                        #[cfg(feature = "test-support")]
                        if let Some(trace) = incoming_trace.take() {
                            match &handshake {
                                Ok(connection) => trace.connected(connection),
                                Err(error) => trace.failed(super::fixture_activity::handshakes::incoming(error).0),
                            }
                        }
                        #[cfg(feature = "test-support")]
                        if let Some(observation) = observation {
                            observation.finish(handshake.as_ref().err().map(super::fixture_activity::handshakes::incoming));
                        }
                        #[cfg(feature = "test-support")]
                        fixture_sample.handshake(handshake.is_ok());
                        let connection = handshake?;
                        establish_connection(connection, false, hello, sender.clone(), admission).await
                    })
                    .await
                    {
                        Ok(Ok(())) => {}
                        Ok(Err(error)) => {
                            let _ = sender
                                .send(InternalRoomEvent::Failed(Notice::Connection(
                                    Operation::Incoming, crate::errors::cause(&error),
                                )))
                                .await;
                        }
                        Err(_) => {
                            #[cfg(feature = "test-support")]
                            if let Some(trace) = incoming_trace.take() {
                                trace.failed("campfire-incoming-deadline");
                            }
                        }
                    }
                });
            }
            Some(event) = incoming.recv() => match event {
                event if !event_uses_active_connection(&event, &peers) => continue,
                InternalRoomEvent::Received(ref id, _, _) if peers.get(id).is_some_and(|(member, _, _)| admission.access.is_revoked(member.address.id)) => continue,
                InternalRoomEvent::InvitationUpdated(updated) => {
                    invite = updated;
                    let _ = events.send(Event::InvitationUpdated(invite.clone())).await;
                }
                InternalRoomEvent::Received(id, _, RoomMessage::InvitationUpdated(updated))
                    if id == invite.host.id.to_string() && !is_host => {
                    if admission.remember_invitation(updated.clone()).is_ok_and(|changed| changed) {
                        invite = updated;
                        let _ = events.send(Event::InvitationUpdated(invite.clone())).await;
                    }
                }
                InternalRoomEvent::AdmissionRejected(id) => {
                    if !peers.contains_key(&id) {
                        rejected.insert(id);
                    }
                }
                InternalRoomEvent::AdmissionRequested { id, member, decision } => {
                    let key = member.address.id.to_string();
                    if admission.can_approve()
                        && pending_admissions.len() < 32
                        && !pending_admissions.values().any(|(existing, _)| existing == &key)
                    {
                        pending_admissions.insert(id.clone(), (key, decision));
                        let _ = events.send(Event::AdmissionRequested { id, member }).await;
                    }
                }
                InternalRoomEvent::OwnAccessRevoked => {
                    if admission.access.is_revoked(own.address.id) && !access_recovery.waiting(std::time::Instant::now()) { let _ = events.send(Event::AccessRevoked).await; break; }
                }
                InternalRoomEvent::DelegationsChanged(decisions) => {
                    for (_, _, sender) in peers.values() { super::delegations::send(sender.clone(), decisions.clone()); }
                    enforce_delegations(&admission, &peers, &active_authorizations, &mut voice_gates, &events).await;
                }
                InternalRoomEvent::Received(_, _, RoomMessage::AdmissionDelegations(decisions)) => {
                    if let Ok(changed) = admission.delegations.apply_many(decisions) && !changed.is_empty() {
                        for (_, _, sender) in peers.values() { super::delegations::send(sender.clone(), changed.clone()); }
                        enforce_delegations(&admission, &peers, &active_authorizations, &mut voice_gates, &events).await;
                    }
                }
                InternalRoomEvent::AccessChanged(decision) => {
                    broadcast_access(&peers, &decision);
                    if enforce_access(&admission, &peers, &mut voice_gates, own.address.id, &access_recovery, &events).await { break; }
                        enforce_delegations(&admission, &peers, &active_authorizations, &mut voice_gates, &events).await;
                }
                InternalRoomEvent::Received(_, _, RoomMessage::SharedPins(decisions)) => {
                    if let Ok(changed) = shared_pins.apply_many(decisions) && !changed.is_empty() {
                        for (_, _, sender) in peers.values() { super::pins::send(sender.clone(), changed.clone()); }
                        let _ = events.send(Event::SharedPins(shared_pins.all())).await;
                    }
                }
                InternalRoomEvent::Received(_, _, RoomMessage::AccessDecision(decision)) => {
                    if let Ok(true) = admission.access.apply(decision.clone()) {
                        broadcast_access(&peers, &decision);
                        if enforce_access(&admission, &peers, &mut voice_gates, own.address.id, &access_recovery, &events).await { break; }
                        enforce_delegations(&admission, &peers, &active_authorizations, &mut voice_gates, &events).await;
                    }
                }
                InternalRoomEvent::AdmissionFinished(id) => {
                    pending_admissions.remove(&id);
                    let _ = events.send(Event::AdmissionFinished(id)).await;
                }
                InternalRoomEvent::Connected {
                    attempt,
                    authorization,
                    automatic_admission_deadline,
                    mut member,
                    connection,
                    sender,
                    accepted,
                } => {
                    let id = member.address.id.to_string();
                    member.presence.set_voice_route(member.presence.voice_route());
                    member.presence.normalize_stream_viewers(member.address.id);
                    if let Some(attempt) = attempt
                        && !connecting.complete(&id, &attempt) {
                        connection.close(0u32.into(), b"obsolete room setup");
                        continue;
                    }
                    if let Some(decision) = admission.access.decision(member.address.id) && decision.revoked {
                        let _ = super::access::close_revoked(&connection, &decision);
                        continue;
                    }
                    if let Some((_, current, _)) = peers.get(&id)
                        && !prefer_replacement(&own_id, &id, current.side(), connection.side()) {
                        connection.close(0u32.into(), b"duplicate");
                        continue;
                    }
                    if let Some(decision) = admission.access.decision(own.address.id) && decision.revoked {
                        let _ = super::access::close_revoked(&connection, &decision);
                        continue;
                    }
                    if let Some(permit) = &authorization && admission.verify_permit(permit, member.address.id).is_err() {
                        close_invalid_authority(&admission, &connection, member.address.id, permit);
                        continue;
                    }
                    if authorization.is_none() && member.address.id != invite.host.id
                        && admission.delegations.active(member.address.id).is_none()
                        && !automatic_admission_deadline.is_some_and(|deadline| deadline > timestamp()) {
                        connection.close(0u32.into(), b"organizer lease expired before admission");
                        continue;
                    }
                    // Queue bootstrap routes before snapshots can fill this new control queue.
                    let initial_roster = super::connections::discovery_roster(
                        std::iter::once(&own)
                            .chain(peers.values().map(|(entry, _, _)| entry))
                            .filter(|entry| entry.address.id != member.address.id)
                            .chain(std::iter::once(&member)),
                    );
                    if sender.try_send(RoomMessage::Roster(initial_roster)).is_err() {
                        connection.close(0u32.into(), b"bootstrap cancelled");
                        continue;
                    }
                    // Start reading control messages only for the connection kept in the roster.
                    if !acknowledge_candidate(&connection, peers.get(&id).map(|(_, current, _)| current), accepted) {
                        continue;
                    }
                    #[cfg(feature = "test-support")]
                    crate::reconnect_fixture::record_room_link(endpoint.id(), &connection);
                    if let Some(permit) = authorization { active_authorizations.insert(id.clone(), permit); }
                    else { active_authorizations.remove(&id); }
                    access_recovery.confirmed();
                    queue_access_updates(sender.clone(), admission.access.all());
                    super::pins::send(sender.clone(), shared_pins.all());
                    super::delegations::send(sender.clone(), admission.delegations.all());
                    crate::files::serve(connection.clone(), registry.clone(), uploads.clone());
                    let (video_sender, video_receiver) = tokio::sync::broadcast::channel(16);
                    crate::video_wire::send_stream(
                        connection.clone(),
                        video_receiver,
                        video_send_pressure.clone(),
                    );
                    let incoming_screen = screen_events.clone();
                    let video_subscription = screen_events.clone();
                    crate::video_wire::receive(
                        connection.clone(),
                        id.clone(),
                        move |peer| video_subscription.is_watching(peer),
                        move |peer, packet| incoming_screen.deliver(peer, packet),
                    );
                    screen_egress.insert(id.clone(), connection.clone(), video_sender, viewers.contains_key(&id));
                    let audio_connection = connection.clone();
                    let audio_sender = audio_events.clone();
                    let audio_id = id.clone();
                    let peer_gate = voice_gates.insert(id.clone(), member.presence.voice_route());
                    #[cfg(feature = "test-support")]
                    let voice_trace = crate::voice_timing_fixture::allocate_route();
                    voice_egress.insert(id.clone(), voice::OutgoingVoicePeer {
                        connection: connection.clone(),
                        gate: peer_gate.clone(),
                        #[cfg(feature = "test-support")]
                        trace: voice_trace,
                    });
                    let receiver_route = voice_route.clone();
                    let incoming_screen_audio = screen_events.clone();
                    let keyframe_requests = internal.clone();
                    tokio::spawn(async move {
                        let mut last_keyframe_request: Option<std::time::Instant> = None;
                        while let Ok(packet) = audio_connection.read_datagram().await {
                            if packet.as_ref() == crate::video_wire::KEYFRAME_REQUEST {
                                let now = std::time::Instant::now();
                                if last_keyframe_request.is_none_or(|last| {
                                    now.duration_since(last) >= crate::video_wire::KEYFRAME_REQUEST_INTERVAL
                                }) {
                                    last_keyframe_request = Some(now);
                                    let _ = keyframe_requests.try_send(InternalRoomEvent::VideoKeyframeRequested(
                                        audio_id.clone(), audio_connection.stable_id(),
                                    ));
                                }
                            } else if let Some(received) = voice::ReceivedVoice::parse(&audio_id, packet.clone(), &peer_gate, receiver_route.current()) {
                                audio_sender.send(received);
                            } else if campfire_audio::ScreenAudioInput::is_packet(&packet) {
                                incoming_screen_audio.deliver_audio(&audio_id, packet);
                            }
                        }
                    });
                    let _ = sender.try_send(RoomMessage::Presence(own.presence.clone()));
                    if let Some(address) = &own.contact {
                        if contact_needs_retry(&sender, address) {
                            pending_contacts.insert(id.clone());
                        } else {
                            pending_contacts.remove(&id);
                        }
                    }
                    directory.remember_connection(&member.address, &connection);
                    recent_messages.replay(&id, &sender);
                    #[cfg(feature = "test-support")]
                    if let Some(route) = voice_trace {
                        if let Some((_, previous, _)) = peers.get(&id) {
                            voice_trace_routes.remove(&previous.stable_id());
                        }
                        let sampler = crate::voice_timing_fixture::transport::watch_connection(
                            connection.clone(), route,
                        );
                        voice_trace_routes.insert(connection.stable_id(), (route, sampler));
                    }
                    rejected.remove(&id);
                    peers.insert(id, (member, connection, sender));
                    DiscoveryConnector { endpoint: &endpoint, own: &own, internal: &internal, admission: &admission, recovering_creator }
                        .connect_missing(&mut directory, &peers, &mut connecting, &rejected, None);
                    if !is_host {
                        let _ = events.send(Event::Status(Notice::Clear)).await;
                    }
                    let mut members = vec![own.clone()];
                    members.extend(peers.values().map(|(member, _, _)| member.clone()));
                    let _ = events.send(Event::Members(members.clone())).await;
                    if coordinates_discovery(&own_id, &invite.host.id.to_string(), &peers) {
                        broadcast_roster(&peers, &members);
                    }
                }
                InternalRoomEvent::Received(id, _, RoomMessage::ChangeMessage(change)) => {
                    if peers.contains_key(&id) && change.validate().is_ok() {
                        let _ = events.send(Event::MessageChanged { author: id, change }).await;
                    }
                }
                InternalRoomEvent::Received(id, _, RoomMessage::Reaction(change)) => {
                    if peers.contains_key(&id) && change.is_valid(crate::chat::reactions::valid_reaction_author) {
                        let _ = events.send(Event::Reaction { actor: id, change }).await;
                    }
                }
                InternalRoomEvent::Received(id, _, RoomMessage::Text(mut message)) => {
                    if let Some((member, _, _)) = peers.get(&id)
                        && message.text.len() <= MAX_CHAT_MESSAGE_BYTES
                        && message.id.len() <= 64
                        && message.validate_revision().is_ok()
                        && message.valid_files()
                    {
                        if message.media.as_ref().is_some_and(|media| !media.has_valid_metadata()) {
                            message.media = None;
                        }
                        message.image_previews.retain(|attachment_id, _| {
                            message.attachment.iter().chain(&message.attachments).any(|attachment| {
                                attachment.id == *attachment_id
                                    && campfire_infrastructure::attachment_preview::is_supported_name(&attachment.name)
                            })
                        });
                        message.reply_to = message
                            .reply_to
                            .filter(|reference| !reference.points_to(&id, &message.id));
                        message.author = id;
                        message.name = member.name.clone();
                        let _ = events.send(Event::Message(message)).await;
                    }
                }
                InternalRoomEvent::PreparedFiles { batch, channel, text } => {
                    let mut published = registry.write().await;
                    let attachments = batch.snapshots.into_iter().map(|snapshot| {
                        let attachment = snapshot.attachment;
                        published.insert(attachment.id.clone(), (attachment.clone(), snapshot.path));
                        attachment
                    }).collect();
                    drop(published);
                    let message = ChatMessage {
                        channel,
                        revision: None,
                        id: random_id(),
                        author: own_id.clone(),
                        name: own.name.clone(),
                        text,
                        timestamp: timestamp(),
                        attachment: None,
                        attachments,
                        image_previews: batch.image_previews,
                        media: None,
                        reply_to: None,
                    };
                    uploads.publish(message.id.clone(), message.files().map(|file| file.id.clone()).collect());
                    recent_messages.remember(&message, peers.keys());
                    for (_, _, sender) in peers.values() {
                        if sender.try_send(RoomMessage::Text(message.clone())).is_err() {
                            let _ = events.send(Event::Status(Notice::QueueFull(Delivery::Files))).await;
                        }
                    }
                    let _ = events.send(Event::Message(message)).await;
                    let _ = events.send(Event::FileOfferFinished { success: true }).await;
                }
                InternalRoomEvent::VerifiedFile { id, result } => {
                    verifications.remove(&id);
                    let _ = events.send(Event::FileVerified { id, result }).await;
                }
                InternalRoomEvent::VideoKeyframeRequested(id, _) => {
                    if viewers.contains_key(&id) {
                        video_send_pressure.request_keyframe(std::time::Instant::now());
                    }
                }
                InternalRoomEvent::Received(id, _, RoomMessage::Watch(watch)) => {
                    let Some((viewer, _, _)) = peers.get(&id) else {
                        continue;
                    };
                    screen_egress.set_watching(&id, watch);
                    if watch {
                        viewers.insert(id, viewer.address.id);
                    } else {
                        viewers.remove(&id);
                    }
                    video_send_pressure.set_viewers(viewers.len());
                    if own.presence.update_stream_viewers(viewers.values().copied()) {
                        presence_needs_retry = send_own_presence(&own, &peers);
                        let _ = events.send(Event::Members(room_members(&own, &peers))).await;
                    }
                }
                InternalRoomEvent::Received(id, _, RoomMessage::Presence(mut presence)) => {
                    presence.profile = presence.profile.in_shared_room();
                    if let Some((member, _, _)) = peers.get_mut(&id) {
                        presence.set_voice_route(presence.voice_route());
                        voice_gates.update(&id, presence.voice_route());
                        presence.normalize_stream_viewers(member.address.id);
                        presence.display_name = presence.display_name.as_deref().and_then(super::normalized_display_name);
                        if let Some(name) = &presence.display_name {
                            member.name.clone_from(name);
                        }
                        member.presence = presence;
                    }
                    let _ = events.send(Event::Members(room_members(&own, &peers))).await;
                }
                InternalRoomEvent::Received(id, _, RoomMessage::RequestAvatar(digest)) => {
                    if let Some((_, _, sender)) = peers.get(&id)
                        && let Some(avatar) = own_avatar.as_ref().filter(|avatar| avatar.digest() == digest)
                    {
                        let _ = sender.try_send(RoomMessage::Avatar(avatar.clone()));
                    }
                }
                InternalRoomEvent::Received(id, _, RoomMessage::Avatar(avatar)) => {
                    if peers.get(&id).is_some_and(|(member, _, _)| {
                        member.presence.avatar_digest == Some(avatar.digest())
                    }) {
                        let _ = events.send(Event::Avatar { peer: id, avatar }).await;
                    }
                }
                InternalRoomEvent::Received(id, _, RoomMessage::Contact(address)) => {
                    if let Some((member, _, _)) = peers.get_mut(&id) {
                        member.contact = Some(address);
                    }
                    let mut members = vec![own.clone()];
                    members.extend(peers.values().map(|(member, _, _)| member.clone()));
                    let _ = events.send(Event::Members(members)).await;
                }
                InternalRoomEvent::Received(id, _, RoomMessage::FriendRequest(mut profile)) => {
                    if let Some((member, _, _)) = peers.get(&id)
                        && profile.token.len() == 43
                        && member
                            .contact
                            .as_ref()
                            .is_some_and(|address| address.id == profile.address.id)
                    {
                        profile.name = member.name.clone();
                        profile.room_peer = id.clone();
                        let _ = events.send(Event::FriendRequest { peer: id, profile }).await;
                    }
                }
                InternalRoomEvent::Received(id, _, RoomMessage::FriendAccepted { request_token, mut profile }) => {
                    if let Some((member, _, _)) = peers.get(&id)
                        && profile.token.len() == 43
                        && request_token.len() == 43
                        && member
                            .contact
                            .as_ref()
                            .is_some_and(|address| address.id == profile.address.id)
                    {
                        profile.name = member.name.clone();
                        profile.room_peer = id.clone();
                        let _ = events.send(Event::FriendAccepted { peer: id, request_token, profile }).await;
                    }
                }
                InternalRoomEvent::Received(id, _, RoomMessage::Ring) => {
                    if let Some((member, _, _)) = peers.get(&id) {
                        let _ = events.send(Event::Ring {
                            peer: id,
                            name: member.name.clone(),
                            call_id: None,
                            channel: crate::voice_channels::VoiceChannel::General,
                        }).await;
                    }
                }
                InternalRoomEvent::Received(id, _, RoomMessage::CallInChannel { signal, channel }) => {
                    if signal.is_valid() && signal.outcome == CallOutcome::Ringing
                        && let Some((member, _, _)) = peers.get(&id) {
                        let _ = events.send(Event::Ring { peer: id, name: member.name.clone(), call_id: Some(signal.call_id), channel }).await;
                    }
                }
                InternalRoomEvent::Received(id, _, RoomMessage::CallSignal(signal)) => {
                    if signal.is_valid() && let Some((member, _, _)) = peers.get(&id) {
                        let event = if signal.outcome == CallOutcome::Ringing {
                            Event::Ring { peer: id, name: member.name.clone(), call_id: Some(signal.call_id), channel: crate::voice_channels::VoiceChannel::General }
                        } else { Event::CallAnswered { peer: id, signal } };
                        let _ = events.send(event).await;
                    }
                }
                InternalRoomEvent::Received(id, _, RoomMessage::FriendDeclined(request_token)) => {
                    if request_token.len() == 43 {
                        let _ = events.send(Event::FriendDeclined { peer: id, request_token }).await;
                    }
                }
                InternalRoomEvent::Received(id, _, RoomMessage::FriendCancelled(request_token)) => {
                    if request_token.len() == 43 {
                        let _ = events.send(Event::FriendCancelled { peer: id, request_token }).await;
                    }
                }
                InternalRoomEvent::Received(id, _, RoomMessage::FriendDecisionAck(request_token)) => {
                    if request_token.len() == 43 {
                        let _ = events.send(Event::FriendDecisionAck { peer: id, request_token }).await;
                    }
                }
                InternalRoomEvent::Received(id, _, RoomMessage::Roster(members))
                    if peers.contains_key(&id) =>
                {
                    if let Some((peer, _, _)) = peers.get_mut(&id)
                        && let Some(advertised) = members.iter().find(|member| member.address.id == peer.address.id)
                        && super::discovery::valid_address(&advertised.address)
                        && advertised.address != peer.address
                    {
                        peer.address = advertised.address.clone();
                        let _ = events.send(Event::Members(room_members(&own, &peers))).await;
                    }
                    directory.observe_roster(members.into_iter().map(|member| member.address));
                    DiscoveryConnector { endpoint: &endpoint, own: &own, internal: &internal, admission: &admission, recovering_creator }
                        .connect_missing(&mut directory, &peers, &mut connecting, &rejected, None);
                }
                InternalRoomEvent::Disconnected(id, connection_id, access_decision, delegation) => {
                    if let Some(decision) = delegation
                        && let Ok(changed) = admission.delegations.apply_many(vec![decision])
                        && !changed.is_empty() {
                        for (_, _, sender) in peers.values() { super::delegations::send(sender.clone(), changed.clone()); }
                        enforce_delegations(&admission, &peers, &active_authorizations, &mut voice_gates, &events).await;
                    }
                    if let Some(decision) = access_decision
                        && let Ok(changed) = admission.access.apply(decision.clone()) {
                        if changed { broadcast_access(&peers, &decision); }
                        if enforce_access(&admission, &peers, &mut voice_gates, own.address.id, &access_recovery, &events).await { break; }
                        enforce_delegations(&admission, &peers, &active_authorizations, &mut voice_gates, &events).await;
                    }
                    if peers
                        .get(&id)
                        .is_none_or(|(_, connection, _)| connection.stable_id() != connection_id)
                    {
                        continue;
                    }
                    viewers.remove(&id);
                    video_send_pressure.set_viewers(viewers.len());
                    pending_watch_updates.remove(&id);
                    screen_egress.remove(&id);
                    if peers.remove(&id).is_some() {
                        #[cfg(feature = "test-support")]
                        crate::reconnect_fixture::record_room_link_lost(endpoint.id(), &id);
                        #[cfg(feature = "test-support")]
                        voice_trace_routes.remove(&connection_id);
                        active_authorizations.remove(&id);
                        voice_gates.remove(&id);
                        voice_egress.remove(&id);
                        if own.presence.update_stream_viewers(viewers.values().copied()) {
                            presence_needs_retry = send_own_presence(&own, &peers);
                        }
                        let members = room_members(&own, &peers);
                        let _ = events.send(Event::Members(members.clone())).await;
                        if coordinates_discovery(&own_id, &invite.host.id.to_string(), &peers) {
                            broadcast_roster(&peers, &members);
                        }
                    }
                }
                failure @ (InternalRoomEvent::Failed(..) | InternalRoomEvent::DialFailed { .. }) => {
                    let (id, notice) = match failure {
                        InternalRoomEvent::Failed(notice) => (None, notice),
                        InternalRoomEvent::DialFailed { id, attempt, notice } => {
                            if !connecting.complete(&id, &attempt) { continue; }
                            DiscoveryConnector { endpoint: &endpoint, own: &own, internal: &internal, admission: &admission, recovering_creator }
                                .connect_missing(&mut directory, &peers, &mut connecting, &rejected, Some(&id));
                            (Some(id), notice)
                        }
                        _ => unreachable!(),
                    };
                    // An optional cached mesh route must not report a room
                    // failure while another authenticated link is working.
                    let is_creator = id.as_deref() == Some(invite.host.id.to_string().as_str());
                    if is_host || id.as_ref().is_some_and(|id| peers.contains_key(id))
                        || (!peers.is_empty() && !is_creator) { continue; }
                    let status = if is_creator && !peers.is_empty() {
                        Notice::CreatorUnavailable
                    } else { notice };
                    let _ = events.send(Event::Status(status)).await;
                }
                _ => {}
            },
            _ = refresh.tick() => {
                // A handshake can be cancelled while its approval dialog is open.
                let mut expired_admissions = Vec::new();
                pending_admissions.retain(|id, (_, decision)| {
                    if decision.is_closed() {
                        expired_admissions.push(id.clone());
                        false
                    } else { true }
                });
                for id in expired_admissions {
                    let _ = events.send(Event::AdmissionFinished(id)).await;
                }
                let mapping_status = if let Some(mapping) = &mut shared_mapping {
                    if mapping.has_changed().unwrap_or(false) {
                        mapping.borrow_and_update().clone()
                    } else {
                        None
                    }
                } else {
                    router_mapping.as_ref().and_then(|mapping| mapping.updated_status())
                };
                let current_address = endpoint.addr();
                if current_address != own.address {
                    own.address = current_address;
                    broadcast_roster(&peers, std::slice::from_ref(&own));
                }
                if is_host && own.address != invite.host && !own.address.addrs.is_empty() {
                    let mut refreshed = invite.clone();
                    refreshed.host = own.address.clone();
                    if admission.remember_invitation(refreshed.clone()).is_ok() {
                        invite = refreshed;
                        recovering_creator = true;
                        let _ = events.send(Event::InvitationUpdated(invite.clone())).await;
                    }
                }
                if let Some(status) = mapping_status {
                    let _ = events.send(Event::RouterMapping(status)).await;
                }
                let mut members = vec![own.clone()];
                members.extend(peers.values().map(|(member, _, _)| member.clone()));
                if coordinates_discovery(&own_id, &invite.host.id.to_string(), &peers) {
                    broadcast_roster(&peers, &members);
                }
                for (member, connection, _) in peers.values() {
                    #[cfg(feature = "test-support")]
                    crate::reconnect_fixture::sample_room_path(endpoint.id(), connection);
                    directory.remember_connection(&member.address, connection);
                }
                if let Err(error) = directory.flush() { eprintln!("room discovery cache: {error}"); }
                if is_host {
                    for (_, _, sender) in peers.values() {
                        let _ = sender.try_send(RoomMessage::InvitationUpdated(invite.clone()));
                    }
                } else if !peers.contains_key(&invite.host.id.to_string())
                    && !rejected.contains(&invite.host.id.to_string())
                    && !connecting.contains(&invite.host.id.to_string())
                {
                    connecting.connect(
                        endpoint.clone(),
                        invite.host.clone(),
                        super::connections::Handshake { member: own.clone() },
                        internal.clone(),
                        admission.clone(),
                    );
                }
                DiscoveryConnector { endpoint: &endpoint, own: &own, internal: &internal, admission: &admission, recovering_creator }
                    .connect_missing(&mut directory, &peers, &mut connecting, &rejected, None);
            }
        }
    }
    for worker in [
        &outgoing_voice,
        &outgoing_screen_audio,
        &outgoing_screen_video,
    ] {
        worker.abort();
    }
    let _ = tokio::join!(outgoing_voice, outgoing_screen_audio, outgoing_screen_video);
    if let Some(mapping) = router_mapping.as_mut() {
        mapping.request_stop();
    }
    connecting.cancel_all();
    for download in downloads.values() {
        download.progress.cancel();
    }
    for worker in verifications.values() {
        worker.abort();
    }
    for (_, worker) in verifications {
        let _ = worker.await;
    }
    for (_, download) in downloads {
        let _ = download.worker.await;
    }
    if let Err(error) = directory.flush() {
        eprintln!("room discovery cache: {error}");
    }
    drop(pending_admissions);
    if let Some(mapping) = router_mapping {
        mapping.finish().await;
    }
    if incoming_room.is_some() {
        for (_, connection, _) in peers.values() {
            connection.close(0u32.into(), b"room closed");
        }
    } else {
        endpoint.close().await;
    }
    Ok(())
}
#[cfg(feature = "test-support")]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn a_full_peer_queue_retries_the_current_contact_and_stops_after_disconnect() {
        let id = iroh::SecretKey::generate().public();
        let previous = iroh::EndpointAddr::new(id);
        let current = previous
            .clone()
            .with_ip_addr(([127, 0, 0, 1], 41002).into());
        let (sender, mut receiver) = mpsc::channel(1);
        assert!(!contact_needs_retry(&sender, &previous));
        assert!(contact_needs_retry(&sender, &current));
        assert!(
            matches!(receiver.try_recv(), Ok(RoomMessage::Contact(address)) if address == previous)
        );
        assert!(!contact_needs_retry(&sender, &current));
        assert!(
            matches!(receiver.try_recv(), Ok(RoomMessage::Contact(address)) if address == current)
        );
        drop(receiver);
        assert!(!contact_needs_retry(&sender, &current));
    }

    pub(crate) async fn cancelled_candidate_preserves_live_link_and_old_events_are_rejected()
    -> Result<()> {
        let host = super::super::loopback_endpoint_builder()?
            .alpns(vec![ALPN.to_vec()])
            .bind()
            .await?;
        let guest = super::super::loopback_endpoint_builder()?.bind().await?;
        let replacement = super::super::loopback_endpoint_builder()?.bind().await?;
        let scenario = tokio::time::timeout(Duration::from_secs(8), async {
            let (incoming, outgoing) = tokio::join!(
                async { host.accept().await.unwrap().await.unwrap() },
                guest.connect(host.addr(), ALPN)
            );
            let outgoing = outgoing?;
            let (candidate, replacement_outgoing) = tokio::join!(
                async { host.accept().await.unwrap().await.unwrap() },
                replacement.connect(host.addr(), ALPN)
            );
            let replacement_outgoing = replacement_outgoing?;
            let (accepted, receiver) = tokio::sync::oneshot::channel();
            drop(receiver);
            assert!(!acknowledge_candidate(
                &candidate,
                Some(&incoming),
                accepted
            ));
            assert!(incoming.close_reason().is_none());
            assert!(outgoing.close_reason().is_none());
            let (written, received) = tokio::join!(
                async {
                    let mut stream = outgoing.open_uni().await?;
                    stream.write_all(b"original link still works").await?;
                    stream.finish()?;
                    Ok::<_, anyhow::Error>(())
                },
                async {
                    let mut stream = incoming.accept_uni().await?;
                    assert_eq!(stream.read_to_end(64).await?, b"original link still works");
                    Ok::<_, anyhow::Error>(())
                }
            );
            written?;
            received?;

            // Activate a different live connection, then deliver queued state
            // events from the old reader. Every control message uses this gate.
            let (new_incoming, new_outgoing) = tokio::join!(
                async { host.accept().await.unwrap().await.unwrap() },
                replacement.connect(host.addr(), ALPN)
            );
            let new_outgoing = new_outgoing?;
            let (accepted, receiver) = tokio::sync::oneshot::channel();
            assert!(acknowledge_candidate(
                &new_incoming,
                Some(&incoming),
                accepted
            ));
            receiver.await?;
            assert!(incoming.close_reason().is_some());
            let member = Member {
                structured_calls: true,
                name: "Fixture".into(),
                address: replacement.addr(),
                presence: Presence::default(),
                contact: None,
            };
            let id = member.address.id.to_string();
            let (sender, _receiver) = mpsc::channel(8);
            let mut peers = ConnectedPeers::new();
            peers.insert(id.clone(), (member, new_incoming.clone(), sender));
            for message in [
                RoomMessage::Watch(false),
                RoomMessage::Presence(Presence::default()),
                RoomMessage::Roster(Vec::new()),
            ] {
                let stale =
                    InternalRoomEvent::Received(id.clone(), incoming.stable_id(), message.clone());
                assert!(!event_uses_active_connection(&stale, &peers));
                let active =
                    InternalRoomEvent::Received(id.clone(), new_incoming.stable_id(), message);
                assert!(event_uses_active_connection(&active, &peers));
                peers.clear();
                assert!(!event_uses_active_connection(&active, &peers));
                // Restore the current connection for the next message type.
                let (sender, _receiver) = mpsc::channel(8);
                peers.insert(
                    id.clone(),
                    (
                        Member {
                            structured_calls: true,
                            name: "Fixture".into(),
                            address: replacement.addr(),
                            presence: Presence::default(),
                            contact: None,
                        },
                        new_incoming.clone(),
                        sender,
                    ),
                );
            }
            new_incoming.close(0u32.into(), b"access revoked");
            let queued =
                InternalRoomEvent::Received(id, new_incoming.stable_id(), RoomMessage::Watch(true));
            assert!(!event_uses_active_connection(&queued, &peers));
            drop((outgoing, replacement_outgoing, new_outgoing));
            Ok::<_, anyhow::Error>(())
        })
        .await;
        tokio::join!(host.close(), guest.close(), replacement.close());
        scenario??;
        Ok(())
    }

    pub(crate) fn crossed_dials_choose_the_same_connection_at_both_ends() {
        let opposite = |side| match side {
            Side::Client => Side::Server,
            Side::Server => Side::Client,
        };
        for current in [Side::Client, Side::Server] {
            for candidate in [Side::Client, Side::Server] {
                let higher = prefer_replacement("b", "a", current, candidate);
                let lower = prefer_replacement("a", "b", opposite(current), opposite(candidate));
                assert_eq!(higher, lower);
                assert_eq!(higher, current == Side::Server && candidate == Side::Client);
            }
        }
    }
}
