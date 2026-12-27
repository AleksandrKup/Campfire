use super::connections::{Candidate, LinkStep, PendingConnections, broadcast_roster};
use super::discovery::PeerDirectory;
use super::protocol::RoomMessage;
use super::screens::WatchTarget;
use super::voice;
use super::{
    ALPN, Command, Event, InternalRoomEvent, Invite, Member, Presence, RoomChannels, timestamp,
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
use campfire_application::room::notice::{ConnectionCause, Delivery, Notice, Operation};
use campfire_application::session::Identity;
use campfire_infrastructure::profile_avatar::ProfileAvatar;
use std::{
    collections::{BTreeMap, HashSet},
    path::PathBuf,
    time::Duration,
};
use tokio::sync::mpsc;

mod access;
mod attachments;
mod incoming;
mod peer_messages;
mod peers;
use access::{
    broadcast_access, enforce_access, enforce_delegations, policy_notice, queue_access_updates,
};
use peers::{
    ConnectedPeers, DiscoveryConnector, acknowledge_candidate, attach_participant_routes,
    coordinates_discovery, event_uses_active_connection,
};

const MAX_PENDING_INCOMING_ROOM_CONNECTIONS: usize = 64;

fn room_members(own: &Member, peers: &ConnectedPeers) -> Vec<Member> {
    std::iter::once(own)
        .chain(peers.values().map(|(member, _, _)| member))
        .cloned()
        .collect()
}

fn publish_audience(
    pressure: &crate::video_wire::VideoSendPressure,
    own: &Member,
    peers: &ConnectedPeers,
    viewers: &BTreeMap<String, iroh::EndpointId>,
) {
    let compatible = own.presence.hevc_decode
        && viewers.keys().all(|id| {
            peers
                .get(id)
                .is_some_and(|(member, _, _)| member.presence.hevc_decode)
        });
    pressure.set_audience(viewers.len(), compatible);
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PresenceRetry {
    Latest,
    ShareStopped,
}

#[derive(Default)]
struct PresenceDelivery {
    pending: BTreeMap<String, PresenceRetry>,
}

impl PresenceDelivery {
    fn send_to(&mut self, peer: &str, sender: &mpsc::Sender<RoomMessage>, latest: &Presence) {
        use mpsc::error::TrySendError;
        // A stop releases every subscription. One congested viewer must see
        // that edge before the next start, even with a one-slot control queue.
        if latest.sharing && self.pending.get(peer) == Some(&PresenceRetry::ShareStopped) {
            match sender.try_reserve() {
                Ok(slot) => {
                    // Keep the latest voice route and profile while reporting
                    // the interrupted stream. Never replay a stale voice epoch.
                    let stopped = Presence {
                        sharing: false,
                        system_audio: false,
                        broadcast_id: None,
                        stream_viewers: Vec::new(),
                        stream_capture_target_fps: None,
                        stream_target_bps: None,
                        stream_encoded_bps: None,
                        stream_encoded_fps: None,
                        stream_captured_fps: None,
                        stream_source_stages: None,
                        stream_pressure: None,
                        ..latest.update_without_visit()
                    };
                    slot.send(RoomMessage::Presence(stopped));
                }
                Err(TrySendError::Full(_)) => return,
                Err(TrySendError::Closed(_)) => {
                    self.pending.remove(peer);
                    return;
                }
            }
        }
        match sender.try_reserve() {
            Ok(slot) => {
                slot.send(RoomMessage::Presence(latest.update_without_visit()));
                self.pending.remove(peer);
            }
            Err(TrySendError::Full(_)) => {
                let retry = if latest.sharing {
                    PresenceRetry::Latest
                } else {
                    PresenceRetry::ShareStopped
                };
                self.pending.insert(peer.to_owned(), retry);
            }
            Err(TrySendError::Closed(_)) => {
                self.pending.remove(peer);
            }
        }
    }

    fn broadcast(&mut self, own: &Member, peers: &ConnectedPeers) {
        for (peer, (_, _, sender)) in peers {
            self.send_to(peer, sender, &own.presence);
        }
    }

    fn retry(&mut self, own: &Member, peers: &ConnectedPeers) {
        if !self.pending.is_empty() {
            for (peer, (_, _, sender)) in peers {
                if self.pending.contains_key(peer) {
                    self.send_to(peer, sender, &own.presence);
                }
            }
        }
    }
}

fn contact_needs_retry(sender: &mpsc::Sender<RoomMessage>, address: &iroh::EndpointAddr) -> bool {
    matches!(
        sender.try_send(RoomMessage::Contact(address.clone())),
        Err(mpsc::error::TrySendError::Full(_))
    )
}

fn own_address_needs_retry(sender: &mpsc::Sender<RoomMessage>, own: &Member) -> bool {
    matches!(
        sender.try_send(RoomMessage::Roster(super::connections::discovery_roster(
            std::iter::once(own),
        ))),
        Err(mpsc::error::TrySendError::Full(_))
    )
}

fn watch_update_needs_retry(peers: &ConnectedPeers, peer: &str, target: WatchTarget) -> bool {
    peers.get(peer).is_some_and(|(member, _, sender)| {
        target.matches_publisher(&member.presence) && target.send(sender)
    })
}

fn restore_watch(
    pending: &mut BTreeMap<String, WatchTarget>,
    peer: &str,
    sender: &mpsc::Sender<RoomMessage>,
    target: WatchTarget,
) {
    // The old link may have closed before delivering an unsubscribe. Confirm
    // both states, replacing any outstanding retry for that link.
    if target.send(sender) {
        pending.insert(peer.to_owned(), target);
    } else {
        pending.remove(peer);
    }
}

fn remove_previous_visit_viewer(
    viewers: &mut BTreeMap<String, iroh::EndpointId>,
    publisher: &mut Presence,
    peer: &str,
    previous: Option<&Presence>,
    current: &Presence,
) -> bool {
    // Keep an active monitor through a transport change within the same visit.
    // A restarted client must subscribe before it affects the audience or codec.
    previous.is_some_and(|previous| previous.visit != current.visit)
        && viewers.remove(peer).is_some()
        && publisher.update_stream_viewers(viewers.values().copied())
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
        resume,
        shared_endpoint,
        identity_store,
        history,
        edits_full,
        #[cfg(feature = "test-support")]
        fixture_listen_only,
        private_call_members,
        mut commands,
        mut shutdown,
        mut contact_address,
        events,
        chat_events,
        audio,
        audio_events,
        voice_route,
        system_audio,
        system_audio_rejected,
        screen,
        screen_events,
        uploads,
        video_send_pressure,
    } = channels;
    let mut voice_changes = voice_route.subscribe();
    use crate::shared_endpoint::IncomingConnection;
    let mut incoming_room = None;
    let mut shared_mapping = None;
    let mut contact_paths = None;
    let endpoint = if let Some(mut shared_endpoint) = shared_endpoint {
        let Some((binding, incoming)) = shared_endpoint.open_room(&mut shutdown).await? else {
            return Ok(());
        };
        incoming_room = Some(incoming);
        shared_mapping = Some(binding.mapping);
        contact_paths = Some(binding.contact_paths);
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
    own.presence.visit = Some(
        resume
            .as_ref()
            .map_or_else(super::continuity::Visit::fresh, |state| {
                state.previous.next()
            }),
    );
    own.presence.set_voice_route(voice_route.current());
    let own_id = endpoint.id().to_string();
    let is_host = initial
        .as_ref()
        .is_none_or(|peer_index| peer_index.host.id == endpoint.id());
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
    let mut directory = PeerDirectory::load(
        &settings,
        invite.room_id(),
        endpoint.id(),
        admission.returning_routes(),
    )?;
    if let Some(notice) = directory.notice() {
        let _ = events.send(Event::Status(notice)).await;
    }
    if let Some(paths) = &mut contact_paths {
        directory.observe_contacts(&paths.borrow_and_update());
    }
    let (internal, mut incoming) = mpsc::channel(256);
    let incoming_slots = std::sync::Arc::new(tokio::sync::Semaphore::new(
        MAX_PENDING_INCOMING_ROOM_CONNECTIONS,
    ));
    let mut peers = ConnectedPeers::new();
    let mut roster_claims = peers::RosterClaims::default();
    let intake = super::connections::ChatIntake {
        destination: chat_events.destination.clone(),
        history: history.clone(),
        edits_full,
        shutdown: shutdown.clone(),
    };
    let mut chat_events = chat_events.ordered(intake.clone());
    let mut chat_senders = BTreeMap::<String, mpsc::Sender<RoomMessage>>::new();
    let finish_writes = tokio::sync::watch::channel(super::connections::FinalRevisions::new()).0;
    let mut creator_roster_pending = false;
    let mut last_sent_roster: Option<Vec<iroh::EndpointAddr>> = None;
    #[cfg(feature = "test-support")]
    let mut voice_trace_routes = BTreeMap::new();
    let mut active_authorizations = BTreeMap::<String, super::admission::Permit>::new();
    let mut voice_gates = voice::PeerVoiceGates::default();
    let voice_egress = voice::VoiceEgress::default();
    let screen_egress = super::screens::ScreenEgress::new(video_send_pressure.clone());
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
    let mut clock_warning_shown = false;
    let mut recent_messages = super::recent_messages::RecentMessages::default();
    if let Some(state) = resume {
        recent_messages.resume(
            state
                .participants
                .into_iter()
                .filter(|id| *id != endpoint.id() && !admission.access.is_revoked(*id))
                .map(|id| id.to_string()),
        );
    }
    let mut viewers = BTreeMap::new();
    let mut awaiting_next_share = false;
    let mut pending_watch_updates = BTreeMap::<String, WatchTarget>::new();
    let mut presence_delivery = PresenceDelivery::default();
    let mut pending_contacts = HashSet::new();
    let mut pending_own_addresses = HashSet::new();
    let chats = settings
        .parent()
        .context("Не найдена DataCampfire")?
        .join("Chats");
    let mut file_transfers = attachments::FileTransfers::restore(
        attachment_files,
        uploads,
        history.clone(),
        chats,
        invite.room_id(),
        own_id.clone(),
    )
    .await?;
    if !is_host {
        connecting.connect(
            endpoint.clone(),
            directory.connection_route(&invite.host),
            super::connections::Handshake {
                member: own.clone(),
            },
            internal.clone(),
            admission.clone(),
        );
    }
    directory.observe_invitation(&invite);
    if !invite.validity.automatic_admission
        && let Some(seed) = &invite.admission_seed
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
    let mut router_mapping = if mapping_enabled {
        match crate::shared_endpoint::local_ipv4(&endpoint) {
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
                    screen_egress.send_audio(packet, &system_audio_rejected);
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
                if frame.active() && !admission.access.is_revoked(own_key) {
                    screen_egress.send_video(&frame);
                    screen_events.deliver(&own_id, frame.bytes);
                }
            }
        }));
    let mut pending_changes = Vec::new();
    loop {
        // Missing capability (including older clients) is conservatively H.264.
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
                presence_delivery.broadcast(&own, &peers);
                let _ = events.send(Event::Members(room_members(&own, &peers))).await;
            }
            _ = connection_status_tick.tick() => {
                if admission.access.is_revoked(own.address.id) && !access_recovery.waiting(std::time::Instant::now()) {
                    let _ = events.send(Event::AccessRevoked).await; break;
                }
                if !admission.can_approve() {
                    for (id, (_, decision)) in std::mem::take(&mut pending_admissions) {
                        // Losing the organizer role is not a user rejection.
                        // A cancelled decision allows another admission attempt.
                        drop(decision);
                        let _ = events.send(Event::AdmissionFinished(id)).await;
                    }
                }
                pending_watch_updates.retain(|peer, target| {
                    watch_update_needs_retry(&peers, peer, *target)
                });
                if let Some(address) = &own.contact {
                    pending_contacts.retain(|id| peers.get(id).is_some_and(|(_, _, sender)| contact_needs_retry(sender, address)));
                }
                pending_own_addresses.retain(|id| {
                    peers.get(id).is_some_and(|(_, _, sender)| own_address_needs_retry(sender, &own))
                });
                presence_delivery.retry(&own, &peers);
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
                            directory.observe_invitation(&invite);
                            directory.retry_after_admission_change();
                            refresh.reset_immediately();
                            for (_, _, sender) in peers.values() { let _ = sender.try_send(RoomMessage::InvitationUpdated(invite.clone())); }
                            let _ = events.send(Event::InvitationUpdated(invite.clone())).await;
                        }
                        Err(error) => { let _ = events.send(Event::Status(policy_notice(&error))).await; }
                    }
                }
                Some(Command::AdmissionDecision { id, allow }) => {
                    if let Some((_, decision)) = pending_admissions.remove(&id) { let _ = decision.send(allow); }
                }
                Some(Command::Text { id, channel, mut text, media, reply_to }) => {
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
                        channel,
                        revision: None,
                        id,
                        author: own_id.clone(),
                        name: own.name.clone(),
                        text,
                        timestamp: timestamp(),
                        attachment: None,
                        media,
                        reply_to: reply_to.filter(|reference| reference.is_valid()),
                    };
                    recent_messages.remember(&message, peers.keys());
                    for sender in chat_senders.values() {
                        if sender.try_send(RoomMessage::Text(message.clone())).is_err() {
                            let _ = events.send(Event::Status(
                                Notice::QueueFull(Delivery::Message),
                            )).await;
                        }
                    }
                    chat_events.send(Event::Message(message)).await;
                }
                Some(Command::ChangeMessage(change)) => {
                    if change.validate().is_err() {
                        let _ = events.send(Event::Status(Notice::InvalidRevision)).await;
                        continue;
                    }
                    // Local revisions are applied before publication. Echoing one
                    // into a stalled archive would consume a slot for no work.
                    if *shutdown.borrow() {
                        // This select can choose a command and shutdown in
                        // the same turn. Preserve it ahead of the rest.
                        pending_changes.push(change);
                        break;
                    }
                    recent_messages.apply_change(&own_id, &change);
                    if matches!(change.operation, crate::chat::revisions::MessageOperation::Delete) {
                        file_transfers.revoke_message(&change.message_id);
                    }
                    for sender in chat_senders.values() {
                        if sender.try_send(RoomMessage::ChangeMessage(change.clone())).is_err() {
                            let _ = events.send(Event::Status(Notice::QueueFull(Delivery::Revision))).await;
                        }
                    }
                }
                Some(Command::Reaction(change)) => {
                    if !change.is_valid(crate::chat::reactions::valid_reaction_author) {
                        let _ = events.send(Event::Status(Notice::InvalidReaction)).await;
                        continue;
                    }
                    for sender in chat_senders.values() {
                        if sender.try_send(RoomMessage::Reaction(change.clone())).is_err() {
                            let _ = events.send(Event::Status(Notice::QueueFull(Delivery::Reaction))).await;
                        }
                    }
                    chat_events.send(Event::Reaction { actor: own_id.clone(), change }).await;
                }
                Some(Command::OfferFiles { paths, clipboard_images, channel, text }) => {
                    file_transfers.prepare(paths, clipboard_images, channel, text, &internal, &events).await;
                }
                Some(Command::Watch { peer, enabled }) => {
                    let target = if enabled {
                        screen_events.subscription(&peer).unwrap_or_else(|| {
                            // Transport fixtures can explicitly request packets without a player.
                            if cfg!(feature = "test-support") {
                                WatchTarget::select(peers.get(&peer).and_then(|(member, _, _)| member.presence.broadcast_id))
                            } else {
                                WatchTarget::Stop
                            }
                        })
                    } else {
                        WatchTarget::Stop
                    };
                    if watch_update_needs_retry(&peers, &peer, target) {
                        pending_watch_updates.insert(peer, target);
                    } else {
                        pending_watch_updates.remove(&peer);
                    }
                }
                Some(Command::RequestVideoKeyframe(peer)) => {
                    if let Some((_, connection, _)) = peers.get(&peer) {
                        let _ = connection.send_datagram(bytes::Bytes::from_static(crate::video_wire::KEYFRAME_REQUEST));
                    }
                }
                Some(command @ (Command::Presence(_) | Command::ShareStopped { .. })) => {
                    let (mut presence, cleared) = match command {
                        Command::Presence(presence) => (presence, None),
                        Command::ShareStopped { presence, cleared } => (presence, Some(cleared)),
                        _ => unreachable!(),
                    };
                    presence.set_voice_route(voice_route.current());
                    presence.profile = presence.profile.in_shared_room();
                    presence.visit = own.presence.visit;
                    presence.avatar_digest = own.presence.avatar_digest;
                    presence.display_name = presence.display_name.as_deref().and_then(super::normalized_display_name);
                    if let Some(name) = &presence.display_name {
                        own.name.clone_from(name);
                    }
                    presence.broadcast_id = presence.sharing.then(|| {
                        own.presence.broadcast_id.unwrap_or_else(rand::random)
                    });
                    if cleared.is_some() || (own.presence.sharing && !presence.sharing) {
                        awaiting_next_share = true;
                        viewers.clear();
                        screen_egress.clear_viewers();
                    } else if presence.sharing {
                        awaiting_next_share = false;
                    }
                    presence.update_stream_viewers(viewers.values().copied());
                    own.presence = presence;
                    publish_audience(&video_send_pressure, &own, &peers, &viewers);
                    presence_delivery.broadcast(&own, &peers);
                    // Capture runs outside this actor. A queued stop alone
                    // cannot prevent its next frame reaching old viewers.
                    if let Some(cleared) = cleared {
                        let _ = cleared.send(());
                    }
                    let _ = events.send(Event::Members(room_members(&own, &peers))).await;
                }
                Some(Command::SetAvatar(avatar)) => {
                    let digest = avatar.as_ref().map(ProfileAvatar::digest);
                    if own.presence.avatar_digest != digest {
                        own_avatar = avatar;
                        own.presence.avatar_digest = digest;
                        presence_delivery.broadcast(&own, &peers);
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
                Some(Command::Download { peer, request }) => {
                    file_transfers.download(&peer, request, &peers, &events).await;
                }
                Some(Command::VerifyFile(attachment)) => {
                    file_transfers.verify(attachment, &internal);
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
                Some(Command::RetryFixtureAdmissionOnce { peer, failure, armed, observed }) => {
                    admission.retry_once.lock().unwrap().insert(peer, (failure, observed));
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
                    roster_claims.cancel_outgoing();
                    if let Some(mapping) = router_mapping.as_ref() {
                        mapping.network_changed();
                    }
                    if incoming_room.is_none() {
                        endpoint.network_change().await;
                    }
                    directory.retry_after_network_change();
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
                let incoming_trace = match &incoming_connection {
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
                incoming::spawn(
                    incoming_connection, permit, hello, sender, admission,
                    #[cfg(feature = "test-support")] incoming_trace,
                    #[cfg(feature = "test-support")] fixture_sample,
                );
            }
            Some(event) = incoming.recv() => match event {
                event if !event_uses_active_connection(&event, &peers) => continue,
                InternalRoomEvent::Received(ref id, _, _) | InternalRoomEvent::Chat(ref id, _, _, _) if peers.get(id).is_some_and(|(member, _, _)| admission.access.is_revoked(member.address.id)) => continue,
                InternalRoomEvent::InvitationUpdated => {
                    invite = admission.invitation();
                    directory.observe_invitation(&invite);
                    directory.retry_after_admission_change();
                    refresh.reset_immediately();
                    let _ = events.send(Event::InvitationUpdated(invite.clone())).await;
                }
                InternalRoomEvent::Received(id, _, RoomMessage::InvitationUpdated(updated))
                    if id == invite.host.id.to_string() && !is_host => {
                    if admission.remember_invitation(updated.clone()).is_ok_and(|changed| changed) {
                        invite = updated;
                        directory.observe_invitation(&invite);
                        directory.retry_after_admission_change();
                        refresh.reset_immediately();
                        let _ = events.send(Event::InvitationUpdated(invite.clone())).await;
                    }
                }
                InternalRoomEvent::AdmissionRenewed => {
                    directory.update_returning_routes(admission.returning_routes());
                    directory.retry_after_admission_change();
                    // This event can precede activation of an incoming link.
                    // Activation already starts missing dials. An immediate
                    // refresh here would start a second dial to the creator.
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
                InternalRoomEvent::Candidate { link, step } => {
                    let id = link.member.address.id.to_string();
                    if let Some(attempt) = &link.attempt
                        && !connecting.is_current(&id, attempt) {
                        link.connection.close(0u32.into(), b"obsolete room setup");
                        continue;
                    }
                    let entry = link.check_entry(&own, &id, &peers, &admission, invite.host.id);
                    if let Some(attempt) = &link.attempt
                        && (entry.is_none() || matches!(step, LinkStep::Confirmed { .. })) {
                        connecting.complete(&id, attempt);
                    }
                    let Some(peers::CheckedEntry { first_automatic_entry }) = entry else {
                        continue;
                    };
                    let (sender, chat_sender, accepted) = match step {
                        LinkStep::Bootstrap(reply) => {
                            let active = peers.get(&id)
                                .filter(|(_, connection, _)| connection.close_reason().is_none())
                                .and_then(|(member, _, _)| member.presence.visit);
                            if !roster_claims.acquire(
                                own.address.id,
                                link.member.address.id,
                                link.member.presence.visit,
                                active,
                                link.setup.as_ref(),
                            ) {
                                if let Some(attempt) = &link.attempt {
                                    connecting.complete(&id, attempt);
                                }
                                link.connection.close(0u32.into(), b"duplicate");
                                continue;
                            }
                            let mut roster = super::connections::connected_roster(&own, &peers);
                            roster.retain(|entry| entry.address.id != link.member.address.id);
                            roster.extend(super::connections::discovery_roster(std::iter::once(&link.member)));
                            if let Err((cancelled, _)) = reply.send((link, roster))
                                && let Some(attempt) = &cancelled.attempt {
                                connecting.complete(&id, attempt);
                            }
                            continue;
                        }
                        LinkStep::Confirmed { sender, chat_sender, accepted } => (sender, chat_sender, accepted),
                    };
                    let Candidate { authorization, mut member, connection, .. } = *link;
                    member.presence.set_voice_route(member.presence.voice_route());
                    member.presence.normalize_stream_viewers(member.address.id);
                    // Start reading control messages only for the connection kept in the roster.
                    if !acknowledge_candidate(&connection, peers.get(&id).map(|(_, current, _)| current), accepted, (intake.clone(), finish_writes.subscribe())) {
                        continue;
                    }
                    if first_automatic_entry
                        && let Err(error) = admission.remember_witnessed_member(member.address.id) {
                        let _ = events.send(Event::Status(policy_notice(&error))).await;
                    }
                    if first_automatic_entry || is_host {
                        directory.update_returning_routes(admission.returning_routes());
                    }
                    #[cfg(feature = "test-support")]
                    crate::reconnect_fixture::record_room_link(endpoint.id(), &connection);
                    if let Some(permit) = authorization { active_authorizations.insert(id.clone(), permit); }
                    else { active_authorizations.remove(&id); }
                    access_recovery.confirmed();
                    queue_access_updates(sender.clone(), admission.access.all());
                    super::pins::send(sender.clone(), shared_pins.all());
                    super::delegations::send(sender.clone(), admission.delegations.all());
                    file_transfers.serve(&connection);
                    let incoming_screen = screen_events.clone();
                    let video_subscription = screen_events.clone();
                    crate::video_wire::receive(
                        connection.clone(),
                        id.clone(),
                        move |peer| video_subscription.is_watching(peer),
                        move |peer, packet| incoming_screen.deliver(peer, packet),
                    );
                    let audience_changed = remove_previous_visit_viewer(
                        &mut viewers,
                        &mut own.presence,
                        &id,
                        peers.get(&id).map(|(previous, _, _)| &previous.presence),
                        &member.presence,
                    );
                    let resuming_video = viewers.contains_key(&id);
                    screen_egress.insert(id.clone(), connection.clone(), resuming_video);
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
                    if !audience_changed {
                        presence_delivery.send_to(&id, &sender, &own.presence);
                    }
                    if let Some(address) = &own.contact {
                        if contact_needs_retry(&sender, address) {
                            pending_contacts.insert(id.clone());
                        } else {
                            pending_contacts.remove(&id);
                        }
                    }
                    directory.remember_connection(&member.address, &connection);
                    recent_messages.replay(&id, &chat_sender);
                    chat_senders.insert(id.clone(), chat_sender);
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
                    if member.address.id == invite.host.id {
                        clock_warning_shown = false;
                    }
                    if member.presence.sharing || peers.contains_key(&id) {
                        let target = screen_events.subscription(&id)
                            .filter(|target| member.presence.sharing && target.matches_publisher(&member.presence))
                            .unwrap_or(WatchTarget::Stop);
                        restore_watch(&mut pending_watch_updates, &id, &sender, target);
                    }
                    peers.insert(id, (member, connection, sender));
                    publish_audience(&video_send_pressure, &own, &peers, &viewers);
                    if resuming_video {
                        video_send_pressure.request_stream_start();
                    }
                    if audience_changed {
                        presence_delivery.broadcast(&own, &peers);
                    }
                    last_sent_roster = None;
                    creator_roster_pending = !is_host;
                    DiscoveryConnector { endpoint: &endpoint, own: &own, internal: &internal, admission: &admission }
                        .connect_missing(&mut directory, &peers, &mut connecting, &rejected, None);
                    if !is_host && !clock_warning_shown {
                        let _ = events.send(Event::Status(Notice::Clear)).await;
                    }
                    let mut members = vec![own.clone()];
                    members.extend(peers.values().map(|(member, _, _)| member.clone()));
                    let _ = events.send(Event::Members(members.clone())).await;
                    if coordinates_discovery(&own_id, &invite.host.id.to_string(), &peers) {
                        broadcast_roster(&peers, &own, &mut last_sent_roster);
                    }
                }
                InternalRoomEvent::PreparedFiles { batch, channel, text } => {
                    let message = file_transfers.publish(batch, channel, text, &own, &own_id).await;
                    recent_messages.remember(&message, peers.keys());
                    for sender in chat_senders.values() {
                        if sender.try_send(RoomMessage::Text(message.clone())).is_err() {
                            let _ = events.send(Event::Status(Notice::QueueFull(Delivery::Files))).await;
                        }
                    }
                    chat_events.send(Event::Message(message)).await;
                    chat_events.send(Event::FileOfferFinished { success: true }).await;
                }
                InternalRoomEvent::VerifiedFile { id, result } => {
                    file_transfers.finish_verification(&id);
                    let _ = events.send(Event::FileVerified { id, result }).await;
                }
                InternalRoomEvent::VideoKeyframeRequested(id, _) => {
                    if viewers.contains_key(&id) {
                        video_send_pressure.request_keyframe(std::time::Instant::now());
                    }
                }
                InternalRoomEvent::Received(id, _, request @ (RoomMessage::Watch(_) | RoomMessage::WatchBroadcast(_))) => {
                    let watch = match request {
                        RoomMessage::Watch(enabled) => enabled,
                        RoomMessage::WatchBroadcast(selected) => {
                            if !WatchTarget::Broadcast(selected).matches_publisher(&own.presence) {
                                continue;
                            }
                            true
                        }
                        _ => unreachable!(),
                    };
                    // A watch sent for the previous broadcast can arrive
                    // after the stop receipt and before the next start.
                    if watch && awaiting_next_share {
                        continue;
                    }
                    let Some((viewer, _, _)) = peers.get(&id) else {
                        continue;
                    };
                    screen_egress.set_watching(&id, watch);
                    if watch {
                        viewers.insert(id, viewer.address.id);
                    } else {
                        viewers.remove(&id);
                    }
                    publish_audience(&video_send_pressure, &own, &peers, &viewers);
                    if own.presence.update_stream_viewers(viewers.values().copied()) {
                        presence_delivery.broadcast(&own, &peers);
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
                        presence.visit = member.presence.visit;
                        let changed = member.presence.hevc_decode != presence.hevc_decode;
                        member.presence = presence;
                        if changed && viewers.contains_key(&id) {
                            publish_audience(&video_send_pressure, &own, &peers, &viewers);
                        }
                    }
                    let _ = events.send(Event::Members(room_members(&own, &peers))).await;
                }
                InternalRoomEvent::Received(id, _, RoomMessage::Roster(members))
                    if peers.contains_key(&id) =>
                {
                    // A roster comes only after the remote actor has accepted
                    // this exact connection. A local hello alone is too early.
                    recent_messages.confirmed(&id);
                    if let Some((peer, _, _)) = peers.get_mut(&id)
                        && let Some(advertised) = members.iter().find(|member| member.address.id == peer.address.id)
                        && super::discovery::valid_address(&advertised.address)
                        && advertised.address != peer.address
                    {
                        peer.address = advertised.address.clone();
                        creator_roster_pending = !is_host;
                        let _ = events.send(Event::Members(room_members(&own, &peers))).await;
                    }
                    directory.observe_roster(members.into_iter().map(|member| member.address));
                    DiscoveryConnector { endpoint: &endpoint, own: &own, internal: &internal, admission: &admission }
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
                    publish_audience(&video_send_pressure, &own, &peers, &viewers);
                    pending_watch_updates.remove(&id);
                    presence_delivery.pending.remove(&id);
                    screen_egress.remove(&id);
                    chat_senders.remove(&id);
                    if let Some((_, connection, _)) = peers.remove(&id) {
                        connection.close(0u32.into(), b"link ended");
                        last_sent_roster = None;
                        #[cfg(feature = "test-support")]
                        crate::reconnect_fixture::record_room_link_lost(endpoint.id(), &id);
                        #[cfg(feature = "test-support")]
                        voice_trace_routes.remove(&connection_id);
                        active_authorizations.remove(&id);
                        voice_gates.remove(&id);
                        voice_egress.remove(&id);
                        if own.presence.update_stream_viewers(viewers.values().copied()) {
                            presence_delivery.broadcast(&own, &peers);
                        }
                        let members = room_members(&own, &peers);
                        let _ = events.send(Event::Members(members.clone())).await;
                        if coordinates_discovery(&own_id, &invite.host.id.to_string(), &peers) {
                            broadcast_roster(&peers, &own, &mut last_sent_roster);
                        }
                    }
                }
                failure @ (InternalRoomEvent::Failed(..) | InternalRoomEvent::DialFailed { .. }) => {
                    let (id, notice) = match failure {
                        InternalRoomEvent::Failed(notice) => (None, notice),
                        InternalRoomEvent::DialFailed { id, attempt, notice } => {
                            if !connecting.complete(&id, &attempt) { continue; }
                            // Only an explicit refusal blocks retries for this room session.
                            // Expired credentials can be renewed through the creator or an
                            // organizer. A failure from an obsolete attempt cannot block a
                            // replacement attempt because completion is checked first.
                            if !peers.contains_key(&id)
                                && matches!(notice, Notice::Connection(Operation::Dial,
                                    ConnectionCause::Admission(AdmissionFailure::Rejected)))
                            {
                                rejected.insert(id.clone());
                            }
                            DiscoveryConnector { endpoint: &endpoint, own: &own, internal: &internal, admission: &admission }
                                .connect_missing(&mut directory, &peers, &mut connecting, &rejected, Some(&id));
                            (Some(id), notice)
                        }
                        _ => unreachable!(),
                    };
                    if let Notice::Connection(_, ConnectionCause::Admission(
                        reason @ (AdmissionFailure::PermitFromFuture | AdmissionFailure::InvitationFromFuture)
                    )) = &notice {
                        if !clock_warning_shown {
                            clock_warning_shown = true;
                            let _ = events.send(Event::Status(Notice::Admission(*reason))).await;
                        }
                        continue;
                    }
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
                InternalRoomEvent::Chat(id, _, message, permit) => {
                    // A clean remote close may race a revocation while its
                    // already-decoded records wait for room in the archive.
                    if let Some((member, connection, _)) = peers.get(&id)
                        && connection.close_reason().is_some()
                        && (admission.access.is_revoked(own.address.id)
                            || active_authorizations.get(&id).is_some_and(|permit|
                                admission.ensure_active_authority(permit, member.address.id).is_err()))
                    {
                        continue;
                    }
                    if let Some(event) = peer_messages::chat_event(id, message, &peers) {
                        chat_events.commit(permit, event);
                    }
                }
                InternalRoomEvent::Received(id, _, message) => {
                    peer_messages::receive(id, message, &own, &mut peers, own_avatar.as_ref(), &events).await;
                }
            },
            _ = refresh.tick() => {
                if let Some(paths) = &mut contact_paths
                    && paths.has_changed().unwrap_or(false) {
                    directory.observe_contacts(&paths.borrow_and_update());
                }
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
                    pending_own_addresses.clear();
                    for (id, (_, _, sender)) in &peers {
                        if own_address_needs_retry(sender, &own) {
                            pending_own_addresses.insert(id.clone());
                        }
                    }
                    last_sent_roster = None;
                    broadcast_roster(&peers, &own, &mut last_sent_roster);
                }
                if is_host && own.address != invite.host && !own.address.addrs.is_empty() {
                    let mut refreshed = invite.clone();
                    refreshed.host = own.address.clone();
                    if admission.remember_invitation(refreshed.clone()).is_ok() {
                        invite = refreshed;
                        let _ = events.send(Event::InvitationUpdated(invite.clone())).await;
                    }
                }
                if let Some(status) = mapping_status {
                    let _ = events.send(Event::RouterMapping(status)).await;
                }
                if coordinates_discovery(&own_id, &invite.host.id.to_string(), &peers) {
                    broadcast_roster(&peers, &own, &mut last_sent_roster);
                } else if creator_roster_pending {
                    creator_roster_pending = super::connections::exchange_creator_routes(
                        &peers, &invite.host.id.to_string(),
                    );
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
                        directory.connection_route(&invite.host),
                        super::connections::Handshake { member: own.clone() },
                        internal.clone(),
                        admission.clone(),
                    );
                }
                DiscoveryConnector { endpoint: &endpoint, own: &own, internal: &internal, admission: &admission }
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
    chat_events.finish().await;
    if let Some(mapping) = router_mapping.as_mut() {
        mapping.request_stop();
    }
    connecting.cancel_all();
    // A close request can overtake commands accepted by the session. Edits
    // and deletions have already been saved locally by the time they arrive.
    commands.close();
    let leaving = *shutdown.borrow() && !admission.access.is_revoked(own.address.id);
    let close_budget = super::connections::CHAT_DRAIN_TIMEOUT;
    let close_started = tokio::time::Instant::now();
    let mut pending_downloads = Vec::new();
    while let Ok(command) = commands.try_recv() {
        match command {
            Command::Download { request, .. } => pending_downloads.push(request),
            Command::ChangeMessage(change) if leaving && change.validate().is_ok() => {
                pending_changes.push(change);
            }
            _ => {}
        }
    }
    let finish_chat = async {
        if leaving && !peers.is_empty() {
            // Closing the queue rejects new requests, but existing reservations
            // can still deliver edits when a local disk write completes. With no
            // reservations recv() returns immediately. Keep at least half the
            // shared deadline available to the transport.
            let archive_deadline = close_started + super::closing_write_budget();
            while let Ok(Some(command)) =
                tokio::time::timeout_at(archive_deadline, commands.recv()).await
            {
                if let Command::ChangeMessage(change) = command
                    && change.validate().is_ok()
                {
                    pending_changes.push(change);
                }
            }
            let revisions: std::sync::Arc<[_]> = pending_changes.into();
            let final_revisions = peers
                .values()
                .filter(|(member, _, _)| !admission.access.is_revoked(member.address.id))
                .map(|(_, connection, _)| (connection.stable_id(), revisions.clone()))
                .collect();
            finish_writes.send_replace(final_revisions);
            let _ =
                tokio::time::timeout_at(close_started + close_budget, finish_writes.closed()).await;
        }
        // The transfer cleanup and router can take longer. Neither may
        // prolong delivery past the deadline or keep a revoked link alive.
        for (_, connection, _) in peers.values() {
            connection.close(0u32.into(), b"room closed");
        }
    };
    tokio::join!(finish_chat, file_transfers.stop(pending_downloads));
    if let Err(error) = directory.flush() {
        eprintln!("room discovery cache: {error}");
    }
    drop(pending_admissions);
    if let Some(mapping) = router_mapping {
        mapping.finish().await;
    }
    if incoming_room.is_none() {
        endpoint.close().await;
    }
    Ok(())
}
#[cfg(feature = "test-support")]
pub(crate) mod tests;

#[cfg(test)]
mod media_tests {
    use super::*;

    fn next_presence(receiver: &mut mpsc::Receiver<RoomMessage>) -> Presence {
        let Ok(RoomMessage::Presence(presence)) = receiver.try_recv() else {
            panic!("expected a presence update");
        };
        presence
    }

    #[test]
    fn congested_viewer_observes_stop_before_restart_without_delaying_other_viewers() {
        let mut delivery = PresenceDelivery::default();
        let (slow, mut queued) = mpsc::channel(1);
        let (fast, mut available) = mpsc::channel(2);
        slow.try_send(RoomMessage::Watch(true)).unwrap();
        let stopped = Presence::default();
        let mut restarted = Presence {
            sharing: true,
            system_audio: true,
            muted: true,
            voice: true,
            voice_channel: Some(crate::voice_channels::VoiceChannel::General),
            voice_epoch: 7,
            ..Default::default()
        };
        for presence in [&stopped, &restarted] {
            delivery.send_to("slow", &slow, presence);
            delivery.send_to("fast", &fast, presence);
        }
        assert_eq!(next_presence(&mut available), stopped);
        assert_eq!(next_presence(&mut available), restarted);
        assert!(matches!(queued.try_recv(), Ok(RoomMessage::Watch(true))));
        delivery.send_to("slow", &slow, &restarted);
        let interrupted = next_presence(&mut queued);
        assert!(!interrupted.sharing && !interrupted.system_audio);
        assert!(interrupted.muted);
        assert_eq!(interrupted.voice_route(), restarted.voice_route());
        assert_eq!(delivery.pending.len(), 1);
        restarted.muted = false;
        delivery.send_to("slow", &slow, &restarted);
        assert_eq!(next_presence(&mut queued), restarted);
        assert!(delivery.pending.is_empty());
        assert!(available.try_recv().is_err());
    }

    #[test]
    fn new_visit_drops_only_the_restarted_viewer_before_codec_selection() {
        let first = iroh::SecretKey::generate().public();
        let second = iroh::SecretKey::generate().public();
        let mut viewers = BTreeMap::from([("first".into(), first), ("second".into(), second)]);
        let mut publisher = Presence {
            sharing: true,
            ..Default::default()
        };
        publisher.update_stream_viewers(viewers.values().copied());
        let visit = super::super::continuity::Visit::fresh();
        let previous = Presence {
            visit: Some(visit),
            ..Default::default()
        };
        assert!(!remove_previous_visit_viewer(
            &mut viewers,
            &mut publisher,
            "first",
            Some(&previous),
            &previous,
        ));
        assert_eq!(viewers.len(), 2);
        let replacement = Presence {
            visit: Some(visit.next()),
            ..Default::default()
        };
        assert!(remove_previous_visit_viewer(
            &mut viewers,
            &mut publisher,
            "first",
            Some(&previous),
            &replacement,
        ));
        assert_eq!(viewers.len(), 1);
        assert_eq!(publisher.stream_viewers, [second]);
    }

    #[test]
    fn replacement_confirms_unwatch_and_replaces_outdated_watch_retry() {
        let (sender, mut receiver) = mpsc::channel(1);
        let mut pending = BTreeMap::new();
        sender.try_send(RoomMessage::Watch(true)).unwrap();
        restore_watch(&mut pending, "publisher", &sender, WatchTarget::Legacy);
        assert_eq!(pending.get("publisher"), Some(&WatchTarget::Legacy));
        restore_watch(&mut pending, "publisher", &sender, WatchTarget::Stop);
        assert_eq!(pending.get("publisher"), Some(&WatchTarget::Stop));
        assert!(matches!(receiver.try_recv(), Ok(RoomMessage::Watch(true))));
        restore_watch(&mut pending, "publisher", &sender, WatchTarget::Stop);
        assert!(matches!(receiver.try_recv(), Ok(RoomMessage::Watch(false))));
        assert!(pending.is_empty());
        restore_watch(&mut pending, "publisher", &sender, WatchTarget::Legacy);
        assert!(matches!(receiver.try_recv(), Ok(RoomMessage::Watch(true))));
        let mut presence = Presence {
            sharing: true,
            broadcast_id: Some(3),
            ..Default::default()
        };
        let request = WatchTarget::select(presence.broadcast_id);
        restore_watch(&mut pending, "publisher", &sender, request);
        assert!(matches!(
            receiver.try_recv(),
            Ok(RoomMessage::WatchBroadcast(3))
        ));
        assert!(request.matches_publisher(&presence));
        presence.broadcast_id = Some(4);
        assert!(!request.matches_publisher(&presence));
        presence.broadcast_id = None;
        assert!(!request.matches_publisher(&presence));
    }
}
