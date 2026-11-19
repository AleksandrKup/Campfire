use crate::call_states::{CallOutcome, CallSignal};
use anyhow::{Context, Result, ensure};
use iroh::{
    Endpoint, EndpointAddr, SecretKey,
    endpoint::{Connection, RecvStream, SendStream, presets},
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, mpsc},
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    sync::{RwLock, mpsc as channel},
};
const ALPN: &[u8] = b"campfire/contacts/2";
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Friend {
    pub name: String,
    #[serde(rename = "addr")]
    pub address: EndpointAddr,
    pub room_peer: String,
    pub token: String,
}
pub enum Command {
    Friends(Vec<Friend>),
    Name(String),
    Call {
        friend: String,
        invite: crate::network::Invite,
        call_id: Option<String>,
    },
    Answer {
        friend: String,
        accepted: bool,
        signal: Option<CallSignal>,
    },
    Stop,
}
pub enum Event {
    Ready(EndpointAddr),
    Online {
        id: String,
        online: bool,
        name: String,
        address: Option<EndpointAddr>,
    },
    Call {
        id: String,
        name: String,
        invite: crate::network::Invite,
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
}
pub struct Service {
    pub commands: channel::Sender<Command>,
    pub events: mpsc::Receiver<Event>,
}
impl Drop for Service {
    fn drop(&mut self) {
        let _ = self.commands.try_send(Command::Stop);
    }
}
#[derive(Serialize, Deserialize)]
enum ContactMessage {
    Ping,
    Call(crate::network::Invite),
    Answer(bool),
}
#[derive(Serialize, Deserialize)]
struct ContactRequest {
    token: String,
    body: ContactMessage,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    call_signal: Option<CallSignal>,
}
#[derive(Serialize, Deserialize)]
struct ContactReply {
    #[serde(default)]
    structured_calls: bool,
    name: String,
    #[serde(rename = "addr")]
    address: EndpointAddr,
}
enum Update {
    Seen {
        id: String,
        name: String,
        address: Option<EndpointAddr>,
    },
}
pub fn start(directory: PathBuf, name: String, friends: Vec<Friend>, local: bool) -> Service {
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
                name,
                friends,
                local,
                receiver,
                events.clone(),
            ))
        })();
        if let Err(error) = result {
            eprintln!("contacts: {error:#}");
            let _ = events.send(Event::Status("Не удалось подключить список друзей".into()));
        }
    });
    Service {
        commands,
        events: event_receiver,
    }
}
async fn run_contact_service(
    directory: PathBuf,
    name: String,
    friends: Vec<Friend>,
    local: bool,
    mut commands: channel::Receiver<Command>,
    events: mpsc::Sender<Event>,
) -> Result<()> {
    let path = directory.join("contacts.key");
    let key = match std::fs::read(&path) {
        Ok(bytes) => SecretKey::from_bytes(
            &bytes
                .try_into()
                .map_err(|_| anyhow::anyhow!("Повреждён ключ списка друзей"))?,
        ),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            use std::io::Write;
            let key = SecretKey::generate();
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)?;
            file.write_all(&key.to_bytes())?;
            file.sync_all()?;
            key
        }
        Err(error) => return Err(error.into()),
    };
    let builder = if local {
        crate::network::loopback_endpoint_builder()?
    } else {
        Endpoint::builder(presets::N0)
    };
    let endpoint = builder
        .secret_key(key)
        .alpns(vec![ALPN.to_vec()])
        .bind()
        .await?;
    if !local {
        let _ = tokio::time::timeout(Duration::from_secs(5), endpoint.online()).await;
    }
    let _ = events.send(Event::Ready(endpoint.addr()));
    let friends = Arc::new(RwLock::new(friends));
    let profile = Arc::new(RwLock::new(name));
    let (update, mut updates) = channel::channel(128);
    let mut last_seen: HashMap<String, Instant> = HashMap::new();
    let mut online: HashMap<String, bool> = HashMap::new();
    let period = if local {
        Duration::from_millis(200)
    } else {
        Duration::from_secs(5)
    };
    let expiry = if local {
        Duration::from_secs(1)
    } else {
        Duration::from_secs(15)
    };
    let mut tick = tokio::time::interval(period);
    loop {
        tokio::select! {
            command=commands.recv() => match command {
                Some(Command::Friends(list)) => *friends.write().await = list,
                Some(Command::Name(name)) => {
                    *profile.write().await = name.chars().take(40).collect()
                }
                Some(Command::Call { friend, invite, call_id }) => {
                    let recipient = friends.read().await.iter()
                        .find(|candidate| candidate.address.id.to_string() == friend)
                        .cloned();
                    if let Some(friend) = recipient {
                        let endpoint = endpoint.clone();
                        let events = events.clone();
                        tokio::spawn(async move {
                            let signal = call_id.as_ref().map(|call_id| CallSignal {
                                call_id: call_id.clone(),
                                outcome: CallOutcome::Ringing,
                            });
                            match exchange_contact_message_with_signal(
                                &endpoint, &friend, ContactMessage::Call(invite), signal,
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
                                Err(_) => {
                                    if let Some(call_id) = call_id {
                                        let _ = events.send(Event::CallFailed {
                                            id: friend.address.id.to_string(),
                                            call_id,
                                        });
                                    } else {
                                        let _ = events.send(Event::Status(format!(
                                            "{} сейчас недоступен", friend.name,
                                        )));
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
                        tokio::spawn(async move {
                            let _ = exchange_contact_message_with_signal(
                                &endpoint, &friend, ContactMessage::Answer(accepted), signal,
                            ).await;
                        });
                    }
                }
                Some(Command::Stop) | None => break,
            },
            Some(incoming)=endpoint.accept() => {
                let friends = friends.clone();
                let profile = profile.clone();
                let endpoint = endpoint.clone();
                let events = events.clone();
                let update = update.clone();
                tokio::spawn(async move {
                    let _ = tokio::time::timeout(Duration::from_secs(4), async {
                        let connection = incoming.await?;
                        let remote = connection.remote_id().to_string();
                        let (mut send_stream, mut receive_stream) = connection.accept_bi().await?;
                        let request: ContactRequest = read_contact_message(&mut receive_stream).await?;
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
                        if let Some(signal) = &request.call_signal {
                            ensure!(signal.is_valid(), "Неверный идентификатор вызова");
                            let consistent = match &request.body {
                                ContactMessage::Call(_) => signal.outcome == CallOutcome::Ringing,
                                ContactMessage::Answer(accepted) => {
                                    signal.outcome != CallOutcome::Ringing
                                        && *accepted == (signal.outcome == CallOutcome::Accepted)
                                }
                                ContactMessage::Ping => false,
                            };
                            ensure!(consistent, "Неверное состояние вызова");
                        }
                        write_contact_message(
                            &mut send_stream,
                            &ContactReply {
                                structured_calls: true,
                                name: profile.read().await.clone(),
                                address: endpoint.addr(),
                            },
                        )
                        .await?;
                        send_stream.finish()?;
                        let _ = update
                            .send(Update::Seen {
                                id: remote.clone(),
                                name: friend.name.clone(),
                                address: None,
                            })
                            .await;
                        match request.body {
                            ContactMessage::Ping => {}
                            ContactMessage::Call(invite) => {
                                ensure!(
                                    invite.secret.len() == 43 && invite.version == 1,
                                    "Неверное приглашение"
                                );
                                let _ = events.send(Event::Call {
                                    id: remote,
                                    name: friend.name,
                                    invite,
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
            Some(Update::Seen{ id,name,address } )=updates.recv() => {
                last_seen.insert(id.clone(), Instant::now());
                let changed = online.insert(id.clone(), true) != Some(true);
                if changed || address.is_some() {
                    let _ = events.send(Event::Online {
                        id,
                        online: true,
                        name,
                        address,
                    });
                }
            }
            _=tick.tick() => {
                for friend in friends.read().await.iter().cloned() {
                    let id = friend.address.id.to_string();
                    if last_seen
                        .get(&id)
                        .is_some_and(|seen| seen.elapsed() > expiry)
                        && online.get(&id) == Some(&true)
                    {
                        online.insert(id.clone(), false);
                        let _ = events.send(Event::Online {
                            id: id.clone(),
                            online: false,
                            name: friend.name.clone(),
                            address: None,
                        });
                    }
                    let endpoint = endpoint.clone();
                    let sender = update.clone();
                    tokio::spawn(async move {
                        if let Ok(reply) = exchange_contact_message(&endpoint, &friend, ContactMessage::Ping).await {
                            let _ = sender
                                .send(Update::Seen {
                                    id,
                                    name: reply.name,
                                    address: Some(reply.address),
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
async fn exchange_contact_message(
    endpoint: &Endpoint,
    friend: &Friend,
    body: ContactMessage,
) -> Result<ContactReply> {
    exchange_contact_message_with_signal(endpoint, friend, body, None).await
}
async fn exchange_contact_message_with_signal(
    endpoint: &Endpoint,
    friend: &Friend,
    body: ContactMessage,
    signal: Option<CallSignal>,
) -> Result<ContactReply> {
    tokio::time::timeout(Duration::from_secs(3), async {
        let connection = endpoint.connect(friend.address.clone(), ALPN).await?;
        let result = exchange_on_connection(&connection, friend, body, signal).await;
        connection.close(0u32.into(), b"done");
        result
    })
    .await?
}
async fn exchange_on_connection(
    connection: &Connection,
    friend: &Friend,
    body: ContactMessage,
    signal: Option<CallSignal>,
) -> Result<ContactReply> {
    let (mut send_stream, mut receive_stream) = connection.open_bi().await?;
    write_contact_message(
        &mut send_stream,
        &ContactRequest {
            token: friend.token.clone(),
            body,
            call_signal: signal,
        },
    )
    .await?;
    send_stream.finish()?;
    let reply: ContactReply = read_contact_message(&mut receive_stream).await?;
    ensure!(
        reply.address.id == friend.address.id,
        "Идентичность друга не совпала"
    );
    Ok(reply)
}
async fn write_contact_message<T: Serialize>(stream: &mut SendStream, value: &T) -> Result<()> {
    let bytes = serde_json::to_vec(value)?;
    ensure!(bytes.len() <= 16 * 1024, "Слишком большой пакет");
    stream.write_u32(bytes.len() as u32).await?;
    stream.write_all(&bytes).await?;
    Ok(())
}
async fn read_contact_message<T: DeserializeOwned>(stream: &mut RecvStream) -> Result<T> {
    let length = stream.read_u32().await? as usize;
    ensure!(length <= 16 * 1024, "Слишком большой пакет");
    let mut bytes = vec![0; length];
    stream.read_exact(&mut bytes).await?;
    Ok(serde_json::from_slice(&bytes)?)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn call_metadata_preserves_legacy_contact_messages() {
        #[derive(Deserialize)]
        struct LegacyRequest {
            token: String,
            body: ContactMessage,
        }
        let request = ContactRequest {
            token: "test-token".into(),
            body: ContactMessage::Answer(false),
            call_signal: Some(CallSignal {
                call_id: crate::network::random_id(),
                outcome: CallOutcome::Busy,
            }),
        };
        let legacy: LegacyRequest =
            serde_json::from_slice(&serde_json::to_vec(&request).unwrap()).unwrap();
        assert_eq!(legacy.token, "test-token");
        assert!(matches!(legacy.body, ContactMessage::Answer(false)));
        let request = ContactRequest {
            token: "test-token".into(),
            body: ContactMessage::Ping,
            call_signal: None,
        };
        assert!(
            serde_json::to_value(request)
                .unwrap()
                .get("call_signal")
                .is_none()
        );
        let unknown: CallSignal = serde_json::from_value(
            serde_json::json!({"call_id":crate::network::random_id(),"outcome":"FutureState"}),
        )
        .unwrap();
        assert!(!unknown.is_valid());
    }
    #[test]
    fn readable_address_name_preserves_contact_wire_format() {
        let address = EndpointAddr::new(SecretKey::generate().public());
        let friend = Friend {
            name: "Test friend".into(),
            address: address.clone(),
            room_peer: "test-peer".into(),
            token: "x".repeat(43),
        };
        let serialized = serde_json::to_value(&friend).unwrap();
        assert!(serialized.get("addr").is_some());
        assert!(serialized.get("address").is_none());
        let restored: Friend = serde_json::from_value(serialized).unwrap();
        assert_eq!(restored.address, address);
        let reply = ContactReply {
            structured_calls: true,
            name: "Test reply".into(),
            address: address.clone(),
        };
        let serialized = serde_json::to_value(reply).unwrap();
        assert!(serialized.get("addr").is_some());
        let restored: ContactReply = serde_json::from_value(serialized).unwrap();
        assert_eq!(restored.address, address);
    }
    fn matching_event(service: &Service, predicate: impl Fn(&Event) -> bool) -> Event {
        let deadline = Instant::now() + Duration::from_secs(6);
        while Instant::now() < deadline {
            if let Ok(event) = service.events.recv_timeout(Duration::from_millis(100))
                && predicate(&event)
            {
                return event;
            }
        }
        panic!("Expected contact event did not arrive");
    }
    fn ready(service: &Service) -> EndpointAddr {
        loop {
            if let Event::Ready(address) = service
                .events
                .recv_timeout(Duration::from_secs(10))
                .unwrap()
            {
                return address;
            }
        }
    }
    #[test]
    fn friends_presence_is_authenticated_and_survives_outside_rooms() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join(format!("contact-test-{}", crate::network::random_id()));
        let alice_directory = root.join("a");
        let bob_directory = root.join("b");
        std::fs::create_dir_all(&alice_directory).unwrap();
        std::fs::create_dir_all(&bob_directory).unwrap();
        let alice = start(alice_directory, "Alice".into(), vec![], true);
        let bob = start(bob_directory, "Bob".into(), vec![], true);
        let alice_address = ready(&alice);
        let bob_address = ready(&bob);
        let token = base64::Engine::encode(
            &base64::engine::general_purpose::URL_SAFE_NO_PAD,
            rand::random::<[u8; 32]>(),
        );
        alice
            .commands
            .blocking_send(Command::Friends(vec![Friend {
                name: "Bob".into(),
                address: bob_address.clone(),
                room_peer: "room-b".into(),
                token: token.clone(),
            }]))
            .unwrap();
        bob.commands
            .blocking_send(Command::Friends(vec![Friend {
                name: "Alice".into(),
                address: alice_address,
                room_peer: "room-a".into(),
                token,
            }]))
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(6);
        let mut connected = false;
        while Instant::now() < deadline {
            if let Ok(Event::Online { online: true, .. }) =
                alice.events.recv_timeout(Duration::from_millis(200))
            {
                connected = true;
                break;
            }
        }
        assert!(connected);
        let invite = crate::network::Invite {
            version: 1,
            host: bob_address,
            secret: "x".repeat(43),
            name: "Test call".into(),
        };
        alice
            .commands
            .blocking_send(Command::Call {
                friend: invite.host.id.to_string(),
                invite: invite.clone(),
                call_id: None,
            })
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(6);
        let mut rang = false;
        while Instant::now() < deadline {
            if let Ok(Event::Call { name, .. }) =
                bob.events.recv_timeout(Duration::from_millis(200))
            {
                assert_eq!(name, "Alice");
                rang = true;
                break;
            }
        }
        assert!(rang);
        for outcome in [
            CallOutcome::Accepted,
            CallOutcome::Declined,
            CallOutcome::Busy,
            CallOutcome::Expired,
            CallOutcome::Cancelled,
        ] {
            let call_id = crate::network::random_id();
            alice
                .commands
                .blocking_send(Command::Call {
                    friend: invite.host.id.to_string(),
                    invite: invite.clone(),
                    call_id: Some(call_id.clone()),
                })
                .unwrap();
            let Event::Call {
                id: caller,
                call_id: Some(received_id),
                ..
            } = matching_event(&bob, |event| {
                matches!(
                    event,
                    Event::Call {
                        call_id: Some(_),
                        ..
                    }
                )
            })
            else {
                unreachable!()
            };
            assert_eq!(received_id, call_id);
            let Event::CallDelivered {
                call_id: delivered_id,
                structured,
                ..
            } = matching_event(&alice, |event| matches!(event, Event::CallDelivered { .. }))
            else {
                unreachable!()
            };
            assert!(structured);
            assert_eq!(delivered_id, call_id);
            bob.commands
                .blocking_send(Command::Answer {
                    friend: caller,
                    accepted: outcome == CallOutcome::Accepted,
                    signal: Some(CallSignal {
                        call_id: call_id.clone(),
                        outcome,
                    }),
                })
                .unwrap();
            let Event::Answer {
                signal: Some(signal),
                accepted,
                ..
            } = matching_event(&alice, |event| matches!(event, Event::Answer { .. }))
            else {
                unreachable!()
            };
            assert_eq!(signal.call_id, call_id);
            assert_eq!(signal.outcome, outcome);
            assert_eq!(accepted, outcome == CallOutcome::Accepted);
        }
        drop(bob);
        let deadline = Instant::now() + Duration::from_secs(6);
        let mut offline = false;
        while Instant::now() < deadline {
            if let Ok(Event::Online { online: false, .. }) =
                alice.events.recv_timeout(Duration::from_millis(200))
            {
                offline = true;
                break;
            }
        }
        assert!(offline);
    }
}
