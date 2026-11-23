use crate::call_states::{CallOutcome, CallSignal};
use crate::profile_avatar::{AvatarDigest, ProfileAvatar};
use crate::profile_keys::{self, Identity};
use crate::profile_presence::ProfilePresence;
use anyhow::{Context, Result, ensure};
#[cfg(test)]
use iroh::SecretKey;
use iroh::{EndpointAddr, EndpointId};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, mpsc},
    time::{Duration, Instant},
};
use tokio::sync::{RwLock, mpsc as channel};
mod avatars;
mod direct_messages;
mod presence;
mod protocol;
use presence::{ObservedPresence, PresenceChange};
use protocol::{read_contact_message, write_contact_message};
#[cfg(test)]
mod local_network_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
use protocol::exchange_contact_message;
use protocol::{
    ContactMessage, ContactReply, ContactRequest, exchange_contact_message_with_profile,
};
const ALPN: &[u8] = b"campfire/contacts/8";
pub(crate) use direct_messages::DirectEvent;

#[derive(Clone)]
pub struct Profile {
    pub name: String,
    pub(crate) presence: ProfilePresence,
    pub(crate) avatar: Option<ProfileAvatar>,
}
impl From<&str> for Profile {
    fn from(name: &str) -> Self {
        Self {
            name: name.into(),
            presence: ProfilePresence::default(),
            avatar: None,
        }
    }
}
impl Profile {
    fn normalized(&self) -> Self {
        Self {
            name: crate::networking::room::normalized_display_name(&self.name)
                .unwrap_or_else(|| "Друг".into()),
            presence: self.presence.normalized(),
            avatar: self.avatar.clone(),
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Friend {
    pub name: String,
    #[serde(rename = "addr")]
    pub address: EndpointAddr,
    pub room_peer: String,
    pub token: String,
}
pub enum Command {
    NetworkChanged,
    Friends(Vec<Friend>),
    Profile(Profile),
    Call {
        channel: crate::voice_channels::VoiceChannel,
        friend: String,
        invite: Box<crate::networking::room::Invite>,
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
        message: crate::chat::direct_messages::Message,
    },
    FetchAvatar {
        id: String,
        digest: AvatarDigest,
    },
    Stop,
}
pub struct AdvertisedContact {
    pub name: String,
    pub address: EndpointAddr,
    pub avatar_digest: Option<AvatarDigest>,
}
pub enum Event {
    Ready(EndpointAddr),
    WifiTransportStatus(super::wifi_bypass::TransportStatus),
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
        invite: crate::networking::room::Invite,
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
    Status(String),
    Direct(DirectEvent),
}
pub struct Service {
    #[cfg(test)]
    stopped: mpsc::Receiver<()>,
    pub commands: channel::Sender<Command>,
    pub events: mpsc::Receiver<Event>,
}
impl Drop for Service {
    fn drop(&mut self) {
        let _ = self.commands.try_send(Command::Stop);
    }
}
#[cfg(test)]
impl Service {
    fn stop_and_wait(&self) -> Result<()> {
        let _ = self.commands.blocking_send(Command::Stop);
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
pub fn start(
    directory: PathBuf,
    profile: Profile,
    friends: Vec<Friend>,
    mode: impl Into<crate::networking::mode::EndpointMode>,
) -> Service {
    let mode = mode.into();
    #[cfg(test)]
    let (stop_confirmation, stopped) = mpsc::channel();
    let (commands, receiver) = channel::channel(64);
    let (events, event_receiver) = mpsc::channel();
    std::thread::spawn(move || {
        let result = (|| -> Result<()> {
            let runtime = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()?;
            runtime.block_on(run_contact_service(
                directory,
                profile,
                friends,
                mode,
                receiver,
                events.clone(),
            ))
        })();
        if let Err(error) = result {
            eprintln!("contacts: {error:#}");
            let _ = events.send(Event::Status(format!(
                "Не удалось подключить список друзей: {}",
                crate::networking::errors::message(&error)
            )));
        }
        #[cfg(test)]
        let _ = stop_confirmation.send(());
    });
    Service {
        #[cfg(test)]
        stopped,
        commands,
        events: event_receiver,
    }
}
async fn run_contact_service(
    directory: PathBuf,
    profile: Profile,
    friends: Vec<Friend>,
    mode: crate::networking::mode::EndpointMode,
    mut commands: channel::Receiver<Command>,
    events: mpsc::Sender<Event>,
) -> Result<()> {
    let key = profile_keys::load_or_create(&directory, Identity::Contacts)?;
    let endpoint = super::binding::bind_profile_endpoint(
        &directory,
        key,
        ALPN,
        mode,
        super::binding::ServiceKind::Contacts,
    )
    .await?;
    if mode.uses_external_services()
        && tokio::time::timeout(Duration::from_secs(5), endpoint.online())
            .await
            .is_err()
        && super::wifi_bypass::enabled()
    {
        let _ = events.send(Event::Status(super::wifi_bypass::RELAY_ERROR.into()));
    }
    let _ = events.send(Event::Ready(endpoint.addr()));
    let friends = Arc::new(RwLock::new(friends));
    let profile = Arc::new(RwLock::new(profile.normalized()));
    let direct_history =
        crate::chat::direct_messages::History::new(directory.join("DirectMessages"));
    let (update, mut updates) = channel::channel(128);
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
    let track_wifi = mode.uses_external_services() && super::wifi_bypass::enabled();
    let mut last_wifi_status = None;
    let mut last_address = endpoint.addr();
    loop {
        tokio::select! {
            command=commands.recv() => match command {
                Some(Command::Friends(list)) => {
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
                                        });
                                    }
                                }
                                Err(error) => {
                                    let _ = events.send(Event::Status(format!("Звонок не начался: {}", crate::networking::errors::message(&error))));
                                    if let Some(call_id) = call_id {
                                        let _ = events.send(Event::CallFailed {
                                            id: friend.address.id.to_string(),
                                            call_id,
                                        });
                                    }
                                }
                            }
                        });
                    } else if let Some(call_id) = call_id {
                        let _ = events.send(Event::CallFailed { id: friend, call_id });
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
                    endpoint.network_change().await;
                    tick.reset_immediately();
                }
                Some(Command::Stop) | None => break,
            },
            Some(incoming)=endpoint.accept() => {
                let friends = friends.clone();
                let profile = profile.clone();
                let endpoint = endpoint.clone();
                let events = events.clone();
                let update = update.clone();
                let direct_history = direct_history.clone();
                tokio::spawn(async move {
                    let _ = tokio::time::timeout(Duration::from_secs(4), async {
                        let connection = incoming.await?;
                        let remote = connection.remote_id().to_string();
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
                                friend.address.id.to_string() == remote
                                    && friend.token == request.token
                            })
                            .cloned()
                            .context("Неизвестный друг")?;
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
                                address: endpoint.addr(),
                                presence: own_profile.presence.for_contacts(),
                                direct_receipt,
                                avatar_digest: own_profile.avatar.as_ref().map(ProfileAvatar::digest),
                            },
                        )
                        .await?;
                        send_stream.finish()?;
                        let _ = update
                            .send(SeenContact {
                                id: remote.clone(),
                                presence: request.presence.for_contacts(),
                                probe: None,
                            })
                            .await;
                        match request.body {
                            ContactMessage::Ping
                            | ContactMessage::Avatar(_)
                            | ContactMessage::CallInChannel { .. }
                            | ContactMessage::DirectText(_) => {}
                            ContactMessage::Call(invite) => {
                                let _ = events.send(Event::Call {
                                    id: remote,
                                    name: friend.name,
                                    invite,
                                    channel,
                                    call_id: request.call_signal.map(|signal| signal.call_id),
                                });
                            }
                            ContactMessage::Answer(accepted) => {
                                let _ = events.send(Event::Answer {
                                    id: remote,
                                    accepted,
                                    signal: request.call_signal,
                                });
                            }
                        }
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
                    });
                }
            }
            _=tick.tick() => {
                if track_wifi {
                    let status = super::wifi_bypass::TransportStatus::check(&endpoint);
                    if last_wifi_status.replace(status) != Some(status) {
                        let _ = events.send(Event::WifiTransportStatus(status));
                    }
                    let address = endpoint.addr();
                    if address != last_address {
                        last_address = address.clone();
                        let _ = events.send(Event::Ready(address));
                    }
                }
                for friend in friends.read().await.iter().cloned() {
                    let id = friend.address.id.to_string();
                    if last_seen
                        .get(&id)
                        .is_some_and(|seen| seen.elapsed() > expiry)
                        && online.get(&id) == Some(&true)
                    {
                        online.insert(id.clone(), false);
                        presences.remove(&id);
                        let _ = events.send(Event::Online {
                            id: id.clone(),
                            online: false,
                            advertised: None,
                            presence: ProfilePresence::default(),
                        });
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
    endpoint.close().await;
    Ok(())
}
