use crate::call_states::{CallOutcome, CallSignal};
use crate::contact_model::{Friend, Profile};
use crate::profile_presence::ProfilePresence;
use anyhow::{Context, Result, ensure};
use campfire_application::{
    chat::direct_messages::History,
    network_settings::{
        binding::ProfileBindingFailure,
        upnp::{MappingFailure, MappingReason},
    },
    room::notice::{Notice, Operation},
    session::{Identity, IdentityStore},
};
use campfire_domain::chat::direct_messages::Message;
use campfire_infrastructure::profile_avatar::{AvatarDigest, ProfileAvatar};
use iroh::{EndpointAddr, EndpointId, SecretKey};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, mpsc},
    time::{Duration, Instant},
};
use tokio::sync::{RwLock, mpsc as channel};
mod avatars;
pub(crate) mod direct_messages;
pub(crate) mod presence;
pub(crate) mod protocol;
use presence::{ObservedPresence, PresenceChange};
use protocol::{read_contact_message, write_contact_message};
#[cfg(feature = "test-support")]
pub(crate) mod local_network_tests;
#[cfg(feature = "test-support")]
pub(crate) mod tests;
#[cfg(feature = "test-support")]
use protocol::exchange_contact_message;
use protocol::{
    ContactMessage, ContactReply, ContactRequest, exchange_contact_message_with_profile,
};
const ALPN: &[u8] = b"campfire/contacts/8";
const MAX_PENDING_CONTACT_CONNECTIONS: usize = 32;
pub(super) const SHARED_ALPN: &[u8] = b"campfire/contacts/9";
use super::shared_endpoint::{
    Binding, BindingPublisher, ContactPaths, IncomingConnection, SharedEndpoint,
    selected_direct_path,
};
use iroh::{Endpoint, endpoint::Connection};
use tokio::sync::watch;

#[derive(Clone)]
struct ContactEndpoint {
    endpoint: Endpoint,
    identity: EndpointId,
    shared_paths: Option<watch::Sender<ContactPaths>>,
}

impl ContactEndpoint {
    #[cfg(feature = "test-support")]
    fn dedicated(endpoint: &Endpoint) -> Self {
        Self {
            identity: endpoint.id(),
            endpoint: endpoint.clone(),
            shared_paths: None,
        }
    }

    fn address(&self) -> EndpointAddr {
        EndpointAddr::from_parts(self.identity, self.endpoint.addr().addrs)
    }

    async fn connect(&self, friend: &Friend) -> Result<Connection> {
        let (target, alpn) = if self.shared_paths.is_some() {
            let room_id = friend
                .room_peer
                .parse()
                .context("Неизвестный ключ комнаты друга")?;
            (
                EndpointAddr::from_parts(room_id, friend.address.addrs.clone()),
                SHARED_ALPN,
            )
        } else {
            (friend.address.clone(), ALPN)
        };
        Ok(self.endpoint.connect(target, alpn).await?)
    }

    fn matches_peer(&self, friend: &Friend, authenticated: EndpointId) -> bool {
        if self.shared_paths.is_some() {
            friend
                .room_peer
                .parse::<EndpointId>()
                .is_ok_and(|room_id| room_id == authenticated)
        } else {
            friend.address.id == authenticated
        }
    }

    fn sync_contacts(&self, friends: &[Friend]) {
        if let Some(paths) = &self.shared_paths {
            paths.send_if_modified(|current| {
                let updated: ContactPaths = friends
                    .iter()
                    .filter_map(|friend| friend.room_peer.parse::<EndpointId>().ok())
                    .map(|peer| (peer, current.get(&peer).copied().flatten()))
                    .collect();
                if updated == *current {
                    return false;
                }
                *current = updated;
                true
            });
        }
    }

    fn observe_contact(&self, connection: &Connection) {
        if let Some(paths) = &self.shared_paths
            && let Some(socket) = selected_direct_path(connection)
        {
            paths.send_if_modified(|current| {
                let Some(path) = current.get_mut(&connection.remote_id()) else {
                    return false;
                };
                path.replace(socket) != Some(socket)
            });
        }
    }

    fn forget_paths(&self, peer: Option<EndpointId>) {
        if let Some(paths) = &self.shared_paths {
            paths.send_if_modified(|current| {
                if let Some(peer) = peer {
                    return current.get_mut(&peer).and_then(Option::take).is_some();
                }
                let mut changed = false;
                for socket in current.values_mut() {
                    changed |= socket.take().is_some();
                }
                changed
            });
        }
    }
}

pub use direct_messages::DirectEvent;

pub enum Command {
    NetworkChanged,
    Friends(Vec<Friend>),
    Profile(Profile),
    Call {
        channel: crate::voice_channels::VoiceChannel,
        friend: String,
        invite: Box<crate::room::Invite>,
        call_id: Option<String>,
    },
    Answer {
        friend: String,
        accepted: bool,
        signal: Option<CallSignal>,
    },
    ReadDirectHistory(EndpointId),
    SendDirectText {
        contact: EndpointId,
        message: Message,
    },
    FetchAvatar {
        id: String,
        digest: AvatarDigest,
    },
}
pub struct AdvertisedContact {
    pub name: String,
    pub address: EndpointAddr,
    pub avatar_digest: Option<AvatarDigest>,
}
pub enum Event {
    Ready(EndpointAddr),
    RouterMappingChanged,
    Online {
        id: String,
        online: bool,
        advertised: Option<AdvertisedContact>,
        presence: ProfilePresence,
    },
    Avatar {
        id: String,
        avatar: ProfileAvatar,
    },
    Call {
        channel: crate::voice_channels::VoiceChannel,
        id: String,
        name: String,
        invite: crate::room::Invite,
        call_id: Option<String>,
    },
    Answer {
        id: String,
        accepted: bool,
        signal: Option<CallSignal>,
    },
    CallDelivered {
        id: String,
        call_id: String,
        structured: bool,
    },
    CallFailed {
        id: String,
        call_id: String,
    },
    Status(Notice),
    Direct(DirectEvent),
}
pub struct Service {
    stopped: mpsc::Receiver<()>,
    shutdown: watch::Sender<bool>,
    pub(crate) shared_endpoint: Option<SharedEndpoint>,
    pub commands: channel::Sender<Command>,
    pub events: mpsc::Receiver<Event>,
}
impl Drop for Service {
    fn drop(&mut self) {
        self.shutdown.send_replace(true);
    }
}
impl Service {
    pub(crate) fn stop_and_wait(&self) -> Result<()> {
        self.shutdown.send_replace(true);
        self.stopped
            .recv_timeout(Duration::from_secs(10))
            .context("Contact service did not stop")
    }
}
struct ProbeReply {
    started_at: Instant,
    advertised: AdvertisedContact,
}
struct SeenContact {
    id: String,
    presence: ProfilePresence,
    probe: Option<ProbeReply>,
}
struct ContactChannels {
    commands: channel::Receiver<Command>,
    shutdown: watch::Receiver<bool>,
    events: channel::Sender<Event>,
}

struct ContactStorage {
    directory: PathBuf,
    identities: Arc<dyn IdentityStore>,
    direct_history: Arc<dyn History>,
}

#[cfg(feature = "test-support")]
pub fn start(
    directory: PathBuf,
    profile: Profile,
    friends: Vec<Friend>,
    mode: impl Into<crate::mode::EndpointMode>,
) -> Service {
    let direct_history = Arc::new(campfire_infrastructure::history::JsonHistory::new(
        directory.join("DirectMessages"),
    ));
    start_service(
        ContactStorage {
            directory,
            identities: crate::test_support::identity_store(),
            direct_history,
        },
        profile,
        friends,
        mode.into(),
        false,
    )
}

pub(crate) fn start_shared(
    directory: PathBuf,
    profile: Profile,
    friends: Vec<Friend>,
    mode: impl Into<crate::mode::EndpointMode>,
    direct_history: Arc<dyn History>,
    identities: Arc<dyn IdentityStore>,
) -> Service {
    start_service(
        ContactStorage {
            directory,
            identities,
            direct_history,
        },
        profile,
        friends,
        mode.into(),
        true,
    )
}

fn start_service(
    storage: ContactStorage,
    profile: Profile,
    friends: Vec<Friend>,
    mode: crate::mode::EndpointMode,
    shared: bool,
) -> Service {
    let (shared_endpoint, publisher) = SharedEndpoint::new();
    let shared_owner = shared.then(|| (shared_endpoint.clone(), publisher));
    let (stop_confirmation, stopped) = mpsc::channel();
    let (commands, receiver) = channel::channel(64);
    let (shutdown, shutdown_requested) = watch::channel(false);
    let (events, event_receiver) =
        super::event_queue::channel(shutdown_requested.clone(), |_| None);
    std::thread::spawn(move || {
        let result = (|| -> Result<()> {
            let runtime = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()?;
            runtime.block_on(run_contact_service(
                storage,
                profile,
                friends,
                mode,
                shared_owner,
                ContactChannels {
                    commands: receiver,
                    shutdown: shutdown_requested,
                    events: events.clone(),
                },
            ))
        })();
        if let Err(error) = result {
            eprintln!("contacts: {error:#}");
            let _ = events.blocking_send(Event::Status(Notice::Connection(
                Operation::Contacts,
                crate::errors::cause(&error),
            )));
        }
        let _ = stop_confirmation.send(());
    });
    Service {
        stopped,
        shutdown,
        shared_endpoint: shared.then_some(shared_endpoint),
        commands,
        events: event_receiver,
    }
}

fn load_key(store: &dyn IdentityStore, directory: &Path, identity: Identity) -> Result<SecretKey> {
    let material = store
        .load_or_create(directory, identity)
        .map_err(anyhow::Error::from_boxed)?;
    Ok(SecretKey::from_bytes(&material))
}

async fn run_contact_service(
    ContactStorage {
        directory,
        identities,
        direct_history,
    }: ContactStorage,
    profile: Profile,
    friends: Vec<Friend>,
    mode: crate::mode::EndpointMode,
    shared: Option<(SharedEndpoint, BindingPublisher)>,
    ContactChannels {
        mut commands,
        mut shutdown,
        events,
    }: ContactChannels,
) -> Result<()> {
    let key = load_key(identities.as_ref(), &directory, Identity::Contacts)?;
    let mut incoming_contacts = None;
    let mut router_mapping = None;
    let (mapping_updates, mapping) = watch::channel(None);
    let (path_updates, contact_paths) = watch::channel(ContactPaths::new());
    let endpoint = if let Some((shared, publisher)) = shared {
        let room_key = load_key(identities.as_ref(), &directory, Identity::Room)?;
        let endpoint = super::binding::bind_with_protocols(
            &directory,
            room_key,
            vec![
                super::room::ALPN.to_vec(),
                SHARED_ALPN.to_vec(),
                super::handoff::ALPN.to_vec(),
            ],
            mode,
            super::binding::ServiceKind::Room,
        )
        .await
        .inspect_err(|error| {
            if let Some(failure) = error.downcast_ref::<ProfileBindingFailure>() {
                publisher.send_replace(Some(Err(failure.clone())));
            }
        })?;
        incoming_contacts = Some(shared.route_incoming(endpoint.clone()));
        if super::room::uses_router_mapping(mode) {
            if let Some(port) = endpoint
                .bound_sockets()
                .into_iter()
                .find_map(|socket| socket.is_ipv4().then_some(socket.port()))
            {
                mapping_updates.send_replace(Some(super::room::PortMappingStatus::Pending));
                router_mapping = Some(super::router_mapping::RouterMapping::start(
                    endpoint.clone(),
                    port,
                    &directory,
                ));
            } else {
                mapping_updates.send_replace(Some(super::room::PortMappingStatus::Unavailable(
                    MappingFailure::Open(MappingReason::NoIpv4Socket),
                )));
            }
        }
        publisher.send_replace(Some(Ok(Binding {
            runtime: tokio::runtime::Handle::current(),
            loopback: mode.is_loopback(),
            endpoint: endpoint.clone(),
            mapping,
            contact_paths,
        })));
        // Keep the publication alive until the endpoint has released its lease.
        (endpoint, Some(publisher))
    } else {
        let endpoint = super::binding::bind_profile_endpoint(
            &directory,
            key.clone(),
            ALPN,
            mode,
            super::binding::ServiceKind::Contacts,
        )
        .await?;
        (endpoint, None)
    };
    let (endpoint, publisher) = endpoint;
    let endpoint = ContactEndpoint {
        endpoint,
        identity: key.public(),
        shared_paths: publisher.is_some().then_some(path_updates),
    };
    endpoint.sync_contacts(&friends);
    let _ = events.send(Event::Ready(endpoint.address())).await;
    let friends = Arc::new(RwLock::new(friends));
    let profile = Arc::new(RwLock::new(profile.normalized()));
    let (update, mut updates) = channel::channel(128);
    let incoming_slots = Arc::new(tokio::sync::Semaphore::new(MAX_PENDING_CONTACT_CONNECTIONS));
    let mut last_seen: HashMap<String, Instant> = HashMap::new();
    let mut online: HashMap<String, bool> = HashMap::new();
    let mut presences: HashMap<String, ObservedPresence> = HashMap::new();
    let period = if mode.is_loopback() {
        Duration::from_millis(200)
    } else {
        Duration::from_secs(5)
    };
    let expiry = if mode.is_loopback() {
        Duration::from_secs(1)
    } else {
        Duration::from_secs(15)
    };
    let mut tick = tokio::time::interval(period);
    let mut last_address = endpoint.address();
    loop {
        tokio::select! {
            _ = shutdown.wait_for(|stopped| *stopped) => break,
            command=commands.recv() => match command {
                Some(Command::Friends(list)) => {
                    endpoint.sync_contacts(&list);
                    last_seen.retain(|identity, _| list.iter().any(|friend| friend.address.id.to_string() == *identity));
                    online.retain(|identity, _| list.iter().any(|friend| friend.address.id.to_string() == *identity));
                    presences.retain(|identity, _| list.iter().any(|friend| friend.address.id.to_string() == *identity));
                    *friends.write().await = list;
                }
                Some(Command::Profile(updated)) => {
                    *profile.write().await = updated.normalized()
                }
                Some(Command::Call { friend, invite, call_id, channel }) => {
                    let recipient = friends.read().await.iter()
                        .find(|candidate| candidate.address.id.to_string() == friend)
                        .cloned();
                    if let Some(friend) = recipient {
                        let endpoint = endpoint.clone();
                        let events = events.clone();
                        let presence = profile.read().await.presence.for_contacts();
                        tokio::spawn(async move {
                            let signal = call_id.as_ref().map(|call_id| CallSignal {
                                call_id: call_id.clone(),
                                outcome: CallOutcome::Ringing,
                            });
                            match exchange_contact_message_with_profile(
                                &endpoint, &friend, ContactMessage::CallInChannel { invite: *invite, channel }, signal, presence,
                            ).await {
                                Ok(reply) => {
                                    if let Some(call_id) = call_id {
                                        let _ = events.send(Event::CallDelivered {
                                            id: friend.address.id.to_string(),
                                            call_id,
                                            structured: reply.structured_calls,
                                        }).await;
                                    }
                                }
                                Err(error) => {
                                    let _ = events.send(Event::Status(Notice::Connection(
                                        Operation::Call, crate::errors::cause(&error),
                                    ))).await;
                                    if let Some(call_id) = call_id {
                                        let _ = events.send(Event::CallFailed {
                                            id: friend.address.id.to_string(),
                                            call_id,
                                        }).await;
                                    }
                                }
                            }
                        });
                    } else if let Some(call_id) = call_id {
                        let _ = events.send(Event::CallFailed { id: friend, call_id }).await;
                    }
                }
                Some(Command::Answer { friend, accepted, signal }) => {
                    let recipient = friends.read().await.iter()
                        .find(|candidate| candidate.address.id.to_string() == friend)
                        .cloned();
                    if let Some(friend) = recipient {
                        let endpoint = endpoint.clone();
                        let presence = profile.read().await.presence.for_contacts();
                        tokio::spawn(async move {
                            let _ = exchange_contact_message_with_profile(
                                &endpoint, &friend, ContactMessage::Answer(accepted), signal, presence,
                            ).await;
                        });
                    }
                }
                Some(Command::ReadDirectHistory(contact)) => {
                    let authorized = friends.read().await.iter()
                        .any(|friend| friend.address.id == contact);
                    direct_messages::read_history(
                        direct_history.clone(), contact, authorized, events.clone(),
                    );
                }
                Some(Command::SendDirectText { contact, message }) => {
                    let recipient = friends.read().await.iter()
                        .find(|friend| friend.address.id == contact)
                        .cloned();
                    direct_messages::send_text(
                        endpoint.clone(),
                        direct_history.clone(),
                        contact,
                        recipient,
                        message,
                        profile.read().await.presence.for_contacts(),
                        events.clone(),
                    );
                }
                Some(Command::FetchAvatar { id, digest }) => {
                    let recipient = friends.read().await.iter()
                        .find(|friend| friend.address.id.to_string() == id)
                        .cloned();
                    if let Some(recipient) = recipient {
                        avatars::fetch(endpoint.clone(), recipient, digest, events.clone());
                    }
                }
                Some(Command::NetworkChanged) => {
                    endpoint.forget_paths(None);
                    if let Some(mapping) = router_mapping.as_ref() {
                        mapping.network_changed();
                    }
                    endpoint.endpoint.network_change().await;
                    tick.reset_immediately();
                }
                None => break,
            },
            Some(incoming)=IncomingConnection::next(&endpoint.endpoint, &mut incoming_contacts) => {
                let Ok(permit) = incoming_slots.clone().try_acquire_owned() else {
                    incoming.refuse();
                    continue;
                };
                let friends = friends.clone();
                let profile = profile.clone();
                let endpoint = endpoint.clone();
                let events = events.clone();
                let update = update.clone();
                let direct_history = direct_history.clone();
                tokio::spawn(async move {
                    let _permit = permit;
                    let _ = tokio::time::timeout(Duration::from_secs(4), async {
                        let connection = incoming.finish().await?;
                        let authenticated = connection.remote_id();
                        let (mut send_stream, mut receive_stream) = connection.accept_bi().await?;
                        let mut request: ContactRequest = read_contact_message(&mut receive_stream).await?;
                        let mut channel = crate::voice_channels::VoiceChannel::General;
                        request.body = match request.body {
                            ContactMessage::CallInChannel { invite, channel: selected } => {
                                channel = selected;
                                ContactMessage::Call(invite)
                            }
                            body => body,
                        };
                        let friend = friends
                            .read()
                            .await
                            .iter()
                            .find(|friend| {
                                endpoint.matches_peer(friend, authenticated)
                                    && friend.token == request.token
                            })
                            .cloned()
                            .context("Неизвестный друг")?;
                        let remote = friend.address.id.to_string();
                        if let ContactMessage::Avatar(digest) = request.body {
                            ensure!(request.call_signal.is_none(), "Неверное состояние вызова");
                            let avatar = profile.read().await.avatar.clone();
                            avatars::send(&mut send_stream, avatar, digest).await?;
                            return Ok(());
                        }
                        if let Some(signal) = &request.call_signal {
                            ensure!(signal.is_valid(), "Неверный идентификатор вызова");
                            let consistent = match &request.body {
                                ContactMessage::Call(_) => signal.outcome == CallOutcome::Ringing,
                                ContactMessage::Answer(accepted) => {
                                    signal.outcome != CallOutcome::Ringing
                                        && *accepted == (signal.outcome == CallOutcome::Accepted)
                                }
                                ContactMessage::Ping
                                | ContactMessage::Avatar(_)
                                | ContactMessage::CallInChannel { .. }
                                | ContactMessage::DirectText(_) => false,
                            };
                            ensure!(consistent, "Неверное состояние вызова");
                        }
                        if let ContactMessage::Call(invite) = &request.body {
                            invite.validate()?;
                        }
                        let call_event_slot = if matches!(&request.body, ContactMessage::Call(_) | ContactMessage::Answer(_)) {
                            Some(events.reserve().await?)
                        } else {
                            None
                        };
                        let direct_receipt = if let ContactMessage::DirectText(message) = &request.body {
                            direct_messages::receive_text(
                                direct_history,
                                friend.address.id,
                                message.clone(),
                                &events,
                            ).await?;
                            Some(message.id.clone())
                        } else {
                            None
                        };
                        let own_profile = profile.read().await.clone();
                        write_contact_message(
                            &mut send_stream,
                            &ContactReply {
                                structured_calls: true,
                                name: own_profile.name,
                                address: endpoint.address(),
                                presence: own_profile.presence.for_contacts(),
                                direct_receipt,
                                avatar_digest: own_profile.avatar.as_ref().map(ProfileAvatar::digest),
                            },
                        )
                        .await?;
                        send_stream.finish()?;
                        endpoint.observe_contact(&connection);
                        match (call_event_slot, request.body) {
                            (Some(slot), ContactMessage::Call(invite)) => {
                                slot.send(Event::Call {
                                    id: remote.clone(),
                                    name: friend.name,
                                    invite,
                                    channel,
                                    call_id: request.call_signal.map(|signal| signal.call_id),
                                });
                            }
                            (Some(slot), ContactMessage::Answer(accepted)) => {
                                slot.send(Event::Answer {
                                    id: remote.clone(),
                                    accepted,
                                    signal: request.call_signal,
                                });
                            }
                            _ => {}
                        }
                        let _ = update
                            .send(SeenContact {
                                id: remote,
                                presence: request.presence.for_contacts(),
                                probe: None,
                            })
                            .await;
                        let _ = tokio::time::timeout(Duration::from_secs(1), send_stream.stopped()).await;
                        connection.close(0u32.into(), b"done");
                        Ok::<(), anyhow::Error>(())
                    })
                    .await;
                });
            }
            Some(SeenContact { id, presence, probe }) = updates.recv() => {
                if !friends.read().await.iter().any(|friend| friend.address.id.to_string() == id) { continue; }
                let observation = presences.entry(id.clone()).or_default();
                let change = observation.observe(presence, probe.as_ref().map(|reply| reply.started_at));
                if change == PresenceChange::StaleProbe { continue; }
                last_seen.insert(id.clone(), Instant::now());
                let became_online = online.insert(id.clone(), true) != Some(true);
                if became_online || change == PresenceChange::Changed || probe.is_some() {
                    let _ = events.send(Event::Online {
                        id,
                        online: true,
                        advertised: probe.map(|reply| reply.advertised),
                        presence: observation.profile.clone(),
                    }).await;
                }
            }
            _=tick.tick() => {
                if let Some(status) = router_mapping.as_ref().and_then(|mapping| mapping.updated_status()) {
                    mapping_updates.send_replace(Some(status));
                    let _ = events.send(Event::RouterMappingChanged).await;
                }
                let address = endpoint.address();
                if address != last_address {
                    last_address = address.clone();
                    let _ = events.send(Event::Ready(address)).await;
                }
                for friend in friends.read().await.iter().cloned() {
                    let id = friend.address.id.to_string();
                    if last_seen
                        .get(&id)
                        .is_some_and(|seen| seen.elapsed() > expiry)
                        && online.get(&id) == Some(&true)
                    {
                        online.insert(id.clone(), false);
                        let presence = presences.entry(id.clone()).or_default().expire(Instant::now());
                        if let Ok(peer) = friend.room_peer.parse() {
                            endpoint.forget_paths(Some(peer));
                        }
                        let _ = events.send(Event::Online {
                            id: id.clone(),
                            online: false,
                            advertised: None,
                            presence,
                        }).await;
                    }
                    let endpoint = endpoint.clone();
                    let sender = update.clone();
                    let presence = profile.read().await.presence.for_contacts();
                    let started_at = Instant::now();
                    tokio::spawn(async move {
                        if let Ok(reply) = exchange_contact_message_with_profile(&endpoint, &friend, ContactMessage::Ping, None, presence).await {
                            let _ = sender
                                .send(SeenContact {
                                    id,
                                    presence: reply.presence,
                                    probe: Some(ProbeReply {
                                        started_at,
                                        advertised: AdvertisedContact {
                                            name: reply.name,
                                            address: reply.address,
                                            avatar_digest: reply.avatar_digest,
                                        },
                                    }),
                                })
                                .await;
                        }
                    });
                }
            }
        }
    }
    if let Some(mut mapping) = router_mapping {
        mapping.request_stop();
        mapping.finish().await;
    }
    endpoint.endpoint.close().await;
    if let Some(publisher) = publisher {
        publisher.send_replace(None);
    }
    Ok(())
}
