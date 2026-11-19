use crate::call_states::{CallOutcome, CallSignal};
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use bytes::Bytes;
use iroh::{
    Endpoint, EndpointAddr, SecretKey,
    endpoint::{Connection, RecvStream, SendStream, presets},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::PathBuf,
    sync::mpsc as standard_channel,
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    sync::mpsc,
};
const ALPN: &[u8] = b"campfire/room/3";
const MAX_CONTROL_PACKET_BYTES: usize = 256 * 1024;
pub const MAX_CHAT_MESSAGE_BYTES: usize = 16_384;

pub(crate) fn loopback_endpoint_builder() -> Result<iroh::endpoint::Builder> {
    Ok(Endpoint::builder(presets::Minimal)
        .clear_ip_transports()
        .bind_addr((std::net::Ipv4Addr::LOCALHOST, 0))?)
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Invite {
    pub version: u8,
    pub host: EndpointAddr,
    pub secret: String,
    #[serde(default = "default_room_name")]
    pub name: String,
}
pub fn default_room_name() -> String {
    "Своя компания".into()
}
impl Invite {
    pub fn encode(&self) -> Result<String> {
        Ok(format!(
            "campfire1:{}",
            URL_SAFE_NO_PAD.encode(serde_json::to_vec(self)?)
        ))
    }
    pub fn parse(text: &str) -> Result<Self> {
        ensure!(text.len() < 32_768, "Слишком длинное приглашение");
        let raw = text
            .trim()
            .strip_prefix("campfire1:")
            .context("Нужно приглашение campfire1:…")?;
        let invite: Self = serde_json::from_slice(&URL_SAFE_NO_PAD.decode(raw)?)?;
        ensure!(
            invite.version == 1 && invite.secret.len() == 43,
            "Неизвестный формат приглашения"
        );
        Ok(invite)
    }
    pub fn room_id(&self) -> String {
        use sha2::{Digest, Sha256};
        format!("{:x}", Sha256::digest(self.secret.as_bytes()))
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Member {
    #[serde(default)]
    pub structured_calls: bool,
    pub name: String,
    #[serde(rename = "addr")]
    pub address: EndpointAddr,
    #[serde(default)]
    pub presence: Presence,
    #[serde(default)]
    pub contact: Option<EndpointAddr>,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct Presence {
    pub voice: bool,
    pub muted: bool,
    pub deafened: bool,
    pub sharing: bool,
    pub speaking: bool,
    pub system_audio: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ChatMessage {
    pub id: String,
    pub author: String,
    pub name: String,
    pub text: String,
    pub timestamp: u64,
    #[serde(default)]
    pub attachment: Option<crate::files::Attachment>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media: Option<crate::chat_media::ChatMedia>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::chat_replies::read_reference"
    )]
    pub reply_to: Option<crate::chat_replies::ReplyReference>,
}
#[derive(Clone, Serialize, Deserialize)]
enum RoomMessage {
    Hello { secret: String, member: Member },
    Roster(Vec<Member>),
    Text(ChatMessage),
    Watch(bool),
    Presence(Presence),
    Contact(EndpointAddr),
    FriendRequest(crate::contacts::Friend),
    FriendAccepted(crate::contacts::Friend),
    FriendDeclined,
    Ring,
    CallSignal(CallSignal),
}
pub enum Command {
    Text {
        text: String,
        media: Option<crate::chat_media::ChatMedia>,
        reply_to: Option<crate::chat_replies::ReplyReference>,
    },
    Offer(PathBuf),
    Watch {
        peer: String,
        enabled: bool,
    },
    Presence(Presence),
    Contact(EndpointAddr),
    FriendRequest {
        peer: String,
        profile: crate::contacts::Friend,
    },
    FriendAccepted {
        peer: String,
        profile: crate::contacts::Friend,
    },
    FriendDeclined {
        peer: String,
    },
    Ring {
        call_id: String,
    },
    CallSignal {
        peer: String,
        signal: CallSignal,
    },
    Download {
        peer: String,
        attachment: crate::files::Attachment,
    },
    VerifyFile(crate::files::Attachment),
    Stop,
}
pub enum Event {
    Ready {
        invite: Invite,
        own_id: String,
    },
    Members(Vec<Member>),
    ConnectionStatus(HashMap<String, crate::connection_status::ConnectionStatus>),
    Message(ChatMessage),
    Status(String),
    FileSaved {
        id: String,
        path: PathBuf,
    },
    DownloadStarted {
        id: String,
        progress: std::sync::Arc<crate::file_transfer::TransferProgress>,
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
        profile: crate::contacts::Friend,
    },
    Ring {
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
    },
}
pub struct RoomHandle {
    pub commands: mpsc::Sender<Command>,
    pub events: standard_channel::Receiver<Event>,
    pub audio: mpsc::Sender<Bytes>,
    pub audio_events: standard_channel::Receiver<(String, Bytes)>,
    pub system_audio: mpsc::Sender<Bytes>,
    pub system_audio_events: standard_channel::Receiver<(String, Bytes)>,
    pub screen: mpsc::Sender<Bytes>,
    pub screen_events: standard_channel::Receiver<(String, Bytes)>,
}
impl Drop for RoomHandle {
    fn drop(&mut self) {
        let _ = self.commands.try_send(Command::Stop);
    }
}
enum InternalRoomEvent {
    Connected {
        member: Member,
        connection: Connection,
        sender: mpsc::Sender<RoomMessage>,
        accepted: tokio::sync::oneshot::Sender<()>,
    },
    Received(String, RoomMessage),
    Disconnected(String, usize),
    Failed(String, String),
    Prepared(crate::files::Attachment),
}
struct RoomChannels {
    commands: mpsc::Receiver<Command>,
    events: standard_channel::Sender<Event>,
    audio: mpsc::Receiver<Bytes>,
    audio_events: standard_channel::SyncSender<(String, Bytes)>,
    system_audio: mpsc::Receiver<Bytes>,
    system_audio_events: standard_channel::SyncSender<(String, Bytes)>,
    screen: mpsc::Receiver<Bytes>,
    screen_events: standard_channel::SyncSender<(String, Bytes)>,
}
struct ActiveDownload {
    progress: std::sync::Arc<crate::file_transfer::TransferProgress>,
    worker: tokio::task::JoinHandle<()>,
}
pub fn start(settings: PathBuf, name: String, invite: Option<Invite>, local: bool) -> RoomHandle {
    let (commands, receiver) = mpsc::channel(64);
    let (events, event_receiver) = standard_channel::channel();
    let (audio, audio_receiver) = mpsc::channel(8);
    let (audio_events, audio_event_receiver) = standard_channel::sync_channel(128);
    let (system_audio, system_audio_receiver) = mpsc::channel(16);
    let (system_audio_events, system_audio_event_receiver) = standard_channel::sync_channel(256);
    let (screen, screen_receiver) = mpsc::channel(8);
    let (screen_events, screen_event_receiver) = standard_channel::sync_channel(64);
    std::thread::spawn(move || {
        let result = (|| -> Result<()> {
            let runtime = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()?;
            runtime.block_on(run_room_service(
                settings,
                name,
                invite,
                local,
                RoomChannels {
                    commands: receiver,
                    events: events.clone(),
                    audio: audio_receiver,
                    audio_events,
                    system_audio: system_audio_receiver,
                    system_audio_events,
                    screen: screen_receiver,
                    screen_events,
                },
            ))
        })();
        if let Err(error) = result {
            let _ = events.send(Event::Status(format!("Ошибка сети: {error:#}")));
        }
    });
    RoomHandle {
        commands,
        events: event_receiver,
        audio,
        audio_events: audio_event_receiver,
        system_audio,
        system_audio_events: system_audio_event_receiver,
        screen,
        screen_events: screen_event_receiver,
    }
}
async fn run_room_service(
    settings: PathBuf,
    name: String,
    initial: Option<Invite>,
    local: bool,
    channels: RoomChannels,
) -> Result<()> {
    let RoomChannels {
        mut commands,
        events,
        mut audio,
        audio_events,
        mut system_audio,
        system_audio_events,
        mut screen,
        screen_events,
    } = channels;
    let key_path = settings.join("identity.key");
    let secret_key = match std::fs::read(&key_path) {
        Ok(bytes) => SecretKey::from_bytes(
            &bytes
                .try_into()
                .map_err(|_| anyhow::anyhow!("Повреждён identity.key"))?,
        ),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            let key = SecretKey::generate();
            std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&key_path)?
                .write_all_sync(&key.to_bytes())?;
            key
        }
        Err(error) => return Err(error.into()),
    };
    let builder = if local {
        loopback_endpoint_builder()?
    } else {
        Endpoint::builder(presets::N0)
    };
    let endpoint = builder
        .secret_key(secret_key)
        .alpns(vec![ALPN.to_vec()])
        .bind()
        .await?;
    if !local {
        let _ = events.send(Event::Status("Поиск маршрута подключения…".into()));
        let _ = tokio::time::timeout(Duration::from_secs(5), endpoint.online()).await;
    }
    let mut own = Member {
        structured_calls: true,
        name: name.chars().take(40).collect(),
        address: endpoint.addr(),
        presence: Presence::default(),
        contact: None,
    };
    let own_id = endpoint.id().to_string();
    let is_host = initial
        .as_ref()
        .is_none_or(|peer_index| peer_index.host.id == endpoint.id());
    let mut invite = initial.unwrap_or_else(|| Invite {
        version: 1,
        host: endpoint.addr(),
        secret: URL_SAFE_NO_PAD.encode(rand::random::<[u8; 32]>()),
        name: default_room_name(),
    });
    if is_host {
        invite.host = endpoint.addr();
    }
    let hello = RoomMessage::Hello {
        secret: invite.secret.clone(),
        member: own.clone(),
    };
    let (internal, mut incoming) = mpsc::channel(256);
    let mut peers: BTreeMap<String, (Member, Connection, mpsc::Sender<RoomMessage>)> =
        BTreeMap::new();
    let mut connecting = HashSet::new();
    let registry = crate::files::Registry::default();
    let mut viewers = HashSet::new();
    let mut video_links = std::collections::HashMap::new();
    let mut downloads: std::collections::HashMap<String, ActiveDownload> =
        std::collections::HashMap::new();
    let mut verifications: std::collections::HashMap<String, tokio::task::JoinHandle<()>> =
        std::collections::HashMap::new();
    let verification_slots = std::sync::Arc::new(tokio::sync::Semaphore::new(2));
    let files_root = settings
        .parent()
        .context("Не найдена DataCampfire")?
        .join("Files");
    crate::files::restore(&files_root, &registry).await?;
    if !is_host {
        connecting.insert(invite.host.id.to_string());
        connect_to_member(
            endpoint.clone(),
            invite.host.clone(),
            hello.clone(),
            internal.clone(),
        );
    }
    let _ = events.send(Event::Ready {
        invite: invite.clone(),
        own_id: own_id.clone(),
    });
    let _ = events.send(Event::Members(vec![own.clone()]));
    let mut refresh = tokio::time::interval(Duration::from_secs(4));
    let mut connection_status_tick = tokio::time::interval(Duration::from_secs(1));
    connection_status_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tokio::select! {
            _ = connection_status_tick.tick() => {
                let status = peers.iter().map(|(id, (_, connection, _))| {
                    (id.clone(), crate::connection_status::ConnectionStatus::sample(connection))
                }).collect();
                let _ = events.send(Event::ConnectionStatus(status));
            }
            Some(packet)=system_audio.recv() => {
                for id in &viewers {
                    if let Some((_, connection, _)) = peers.get(id) {
                        let _ = connection.send_datagram(packet.clone());
                    }
                }
            }
            Some(frame)=screen.recv() => {
                for id in &viewers {
                    if let Some(sender) = video_links.get(id) {
                        let _ =
                            tokio::sync::broadcast::Sender::<Bytes>::send(sender, frame.clone());
                    }
                }
                let _ = screen_events.try_send((own_id.clone(), frame));
            }
            Some(packet) = audio.recv() => {
                for (_, connection, _) in peers.values() {
                    let _ = connection.send_datagram(packet.clone());
                }
            }
            command = commands.recv() => match command {
                Some(Command::Text { mut text, media, reply_to }) => {
                    if text.len() > MAX_CHAT_MESSAGE_BYTES {
                        let _ = events.send(Event::Status("Сообщение слишком длинное".into()));
                        continue;
                    }
                    if text.trim().is_empty() {
                        let Some(media) = &media else { continue };
                        text = media.fallback();
                    }
                    let message = ChatMessage {
                        id: random_id(),
                        author: own_id.clone(),
                        name: own.name.clone(),
                        text,
                        timestamp: timestamp(),
                        attachment: None,
                        media,
                        reply_to: reply_to.filter(|reference| reference.is_valid()),
                    };
                    for (_, _, sender) in peers.values() {
                        if sender.try_send(RoomMessage::Text(message.clone())).is_err() {
                            let _ = events.send(Event::Status(
                                "Очередь отправки заполнена: сообщение могло не дойти".into(),
                            ));
                        }
                    }
                    let _ = events.send(Event::Message(message));
                }
                Some(Command::Offer(path)) => {
                    let registry = registry.clone();
                    let root = files_root.clone();
                    let sender = internal.clone();
                    let events = events.clone();
                    tokio::spawn(async move {
                        match crate::files::prepare(path, root, registry).await {
                            Ok(attachment) => {
                                let _ = sender.send(InternalRoomEvent::Prepared(attachment)).await;
                            }
                            Err(error) => {
                                let _ = events
                                    .send(Event::Status(format!("Файл не отправлен: {error:#}")));
                            }
                        }
                    });
                }
                Some(Command::Watch { peer, enabled }) => {
                    if let Some((_, _, sender)) = peers.get(&peer) {
                        let _ = sender.try_send(RoomMessage::Watch(enabled));
                    }
                }
                Some(Command::Presence(presence)) => {
                    own.presence = presence.clone();
                    for (_, _, sender) in peers.values() {
                        let _ = sender.try_send(RoomMessage::Presence(presence.clone()));
                    }
                    let mut members = vec![own.clone()];
                    members.extend(peers.values().map(|(member, _, _)| member.clone()));
                    let _ = events.send(Event::Members(members));
                }
                Some(Command::Contact(address)) => {
                    own.contact = Some(address.clone());
                    for (_, _, sender) in peers.values() {
                        let _ = sender.try_send(RoomMessage::Contact(address.clone()));
                    }
                }
                Some(Command::FriendRequest { peer, profile }) => {
                    if let Some((_, _, sender)) = peers.get(&peer) {
                        let _ = sender.try_send(RoomMessage::FriendRequest(profile));
                    }
                }
                Some(Command::FriendAccepted { peer, profile }) => {
                    if let Some((_, _, sender)) = peers.get(&peer) {
                        let _ = sender.try_send(RoomMessage::FriendAccepted(profile));
                    }
                }
                Some(Command::FriendDeclined { peer }) => {
                    if let Some((_, _, sender)) = peers.get(&peer) {
                        let _ = sender.try_send(RoomMessage::FriendDeclined);
                    }
                }
                Some(Command::Ring { call_id }) => {
                    if !(CallSignal {
                        call_id: call_id.clone(),
                        outcome: CallOutcome::Ringing,
                    }).is_valid() {
                        continue;
                    }
                    let mut targets = Vec::new();
                    let mut eligible = 0;
                    for (member, _, sender) in peers.values() {
                        if member.presence.voice {
                            continue;
                        }
                        eligible += 1;
                        let message = if member.structured_calls {
                            RoomMessage::CallSignal(CallSignal {
                                call_id: call_id.clone(),
                                outcome: CallOutcome::Ringing,
                            })
                        } else {
                            RoomMessage::Ring
                        };
                        if sender.try_send(message).is_ok() {
                            targets.push(member.clone());
                        }
                    }
                    if !targets.is_empty() {
                        let _ = events.send(Event::OutgoingRoomCall { call_id, targets });
                    } else {
                        let _ = events.send(Event::OutgoingRoomCall { call_id, targets });
                        let message = if eligible > 0 {
                            "Не удалось отправить вызов"
                        } else if peers.is_empty() {
                            "В комнате пока нет других участников"
                        } else {
                            "Все уже участвуют в звонке"
                        };
                        let _ = events.send(Event::Status(message.into()));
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
                        let _ = events.send(Event::DownloadStarted { id: attachment.id, progress: download.progress.clone() });
                        continue;
                    }
                    let progress = std::sync::Arc::new(crate::file_transfer::TransferProgress::new(attachment.size));
                    let _ = events.send(Event::DownloadStarted { id: attachment.id.clone(), progress: progress.clone() });
                    if let Some((_, connection, _)) = peers.get(&peer) {
                        let connection = connection.clone();
                        let root = files_root.clone();
                        let events = events.clone();
                        let transfer_progress = progress.clone();
                        let id = attachment.id.clone();
                        let worker = tokio::spawn(async move {
                            let id = attachment.id.clone();
                            match crate::files::download(connection, attachment, root, transfer_progress.clone()).await {
                                Ok(path) => {
                                    let _ = events.send(Event::FileSaved { id, path });
                                }
                                Err(error) => {
                                    let status = if transfer_progress.snapshot().phase == crate::file_transfer::TransferPhase::Cancelled {
                                        "Скачивание отменено".into()
                                    } else { format!("Ошибка скачивания: {error:#}") };
                                    let _ = events.send(Event::Status(status));
                                }
                            }
                        });
                        downloads.insert(id, ActiveDownload { progress, worker });
                    } else {
                        progress.fail(&anyhow::anyhow!("Отправитель файла сейчас не в сети"));
                        let _ =
                            events.send(Event::Status("Отправитель файла сейчас не в сети".into()));
                    }
                }
                Some(Command::VerifyFile(attachment)) => {
                    verifications.retain(|_, worker| !worker.is_finished());
                    if verifications.contains_key(&attachment.id) { continue; }
                    let id = attachment.id.clone();
                    let root = files_root.clone();
                    let events = events.clone();
                    let slots = verification_slots.clone();
                    let worker = tokio::spawn(async move {
                        let result = async {
                            let _permit = slots.acquire_owned().await?;
                            crate::files::verify_download(&root, &attachment).await
                        }.await;
                        let _ = events.send(Event::FileVerified { id: attachment.id,
                            result: result.map_err(|error: anyhow::Error| format!("{error:#}")) });
                    });
                    verifications.insert(id, worker);
                }
                Some(Command::Stop) | None => break,
            },
            Some(incoming_connection) = endpoint.accept() => {
                let hello = hello.clone();
                let sender = internal.clone();
                tokio::spawn(async move {
                    match tokio::time::timeout(Duration::from_secs(12), async {
                        let connection = incoming_connection.await?;
                        establish_room_connection(connection, false, hello, sender.clone()).await
                    })
                    .await
                    {
                        Ok(Ok(())) => {}
                        Ok(Err(error)) => {
                            let _ = sender
                                .send(InternalRoomEvent::Failed(
                                    String::new(),
                                    format!("Входящее соединение: {error:#}"),
                                ))
                                .await;
                        }
                        Err(_) => {}
                    }
                });
            }
            Some(event) = incoming.recv() => match event {
                InternalRoomEvent::Connected {
                    member,
                    connection,
                    sender,
                    accepted,
                } => {
                    let id = member.address.id.to_string();
                    connecting.remove(&id);
                    if peers.contains_key(&id) {
                        connection.close(0u32.into(), b"duplicate");
                        continue;
                    }
                    // Start reading control messages only for the connection kept in the roster.
                    if accepted.send(()).is_err() {
                        connection.close(0u32.into(), b"setup cancelled");
                        continue;
                    }
                    crate::files::serve(connection.clone(), registry.clone());
                    let (video_sender, video_receiver) = tokio::sync::broadcast::channel(16);
                    crate::video_wire::send_stream(connection.clone(), video_receiver);
                    crate::video_wire::receive(
                        connection.clone(),
                        id.clone(),
                        screen_events.clone(),
                    );
                    video_links.insert(id.clone(), video_sender);
                    let audio_connection = connection.clone();
                    let audio_sender = audio_events.clone();
                    let audio_id = id.clone();
                    let system_audio_sender = system_audio_events.clone();
                    tokio::spawn(async move {
                        while let Ok(packet) = audio_connection.read_datagram().await {
                            if crate::voice_codec::VoiceHeader::parse(&packet).is_some() {
                                let _ = audio_sender.try_send((audio_id.clone(), packet));
                            } else if packet.len() == 980 && &packet[..4] == b"CFA2" {
                                let _ = system_audio_sender.try_send((audio_id.clone(), packet));
                            }
                        }
                    });
                    let _ = sender.try_send(RoomMessage::Presence(own.presence.clone()));
                    if let Some(address) = &own.contact {
                        let _ = sender.try_send(RoomMessage::Contact(address.clone()));
                    }
                    peers.insert(id, (member, connection, sender));
                    let mut members = vec![own.clone()];
                    members.extend(peers.values().map(|(member, _, _)| member.clone()));
                    let _ = events.send(Event::Members(members.clone()));
                    if is_host {
                        broadcast_roster(&peers, &members);
                    }
                }
                InternalRoomEvent::Received(id, RoomMessage::Text(mut message)) => {
                    if let Some((member, _, _)) = peers.get(&id)
                        && message.text.len() <= MAX_CHAT_MESSAGE_BYTES
                        && message.id.len() <= 64
                        && message.attachment.as_ref().is_none_or(|attachment| {
                            crate::files::valid_id(&attachment.id)
                                && attachment.name.len() < 1024
                                && attachment.sha256.len() == 64
                        })
                    {
                        if message.media.as_ref().is_some_and(|media| !media.has_valid_metadata()) {
                            message.media = None;
                        }
                        message.reply_to = message
                            .reply_to
                            .filter(|reference| !reference.points_to(&id, &message.id));
                        message.author = id;
                        message.name = member.name.clone();
                        let _ = events.send(Event::Message(message));
                    }
                }
                InternalRoomEvent::Prepared(attachment) => {
                    let message = ChatMessage {
                        id: random_id(),
                        author: own_id.clone(),
                        name: own.name.clone(),
                        text: String::new(),
                        timestamp: timestamp(),
                        attachment: Some(attachment),
                        media: None,
                        reply_to: None,
                    };
                    for (_, _, sender) in peers.values() {
                        let _ = sender.try_send(RoomMessage::Text(message.clone()));
                    }
                    let _ = events.send(Event::Message(message));
                }
                InternalRoomEvent::Received(id, RoomMessage::Watch(watch)) => {
                    if watch {
                        viewers.insert(id);
                    } else {
                        viewers.remove(&id);
                    }
                }
                InternalRoomEvent::Received(id, RoomMessage::Presence(presence)) => {
                    if let Some((member, _, _)) = peers.get_mut(&id) {
                        member.presence = presence;
                    }
                    let mut members = vec![own.clone()];
                    members.extend(peers.values().map(|(member, _, _)| member.clone()));
                    let _ = events.send(Event::Members(members));
                }
                InternalRoomEvent::Received(id, RoomMessage::Contact(address)) => {
                    if let Some((member, _, _)) = peers.get_mut(&id) {
                        member.contact = Some(address);
                    }
                    let mut members = vec![own.clone()];
                    members.extend(peers.values().map(|(member, _, _)| member.clone()));
                    let _ = events.send(Event::Members(members));
                }
                InternalRoomEvent::Received(id, RoomMessage::FriendRequest(mut profile)) => {
                    if let Some((member, _, _)) = peers.get(&id)
                        && profile.token.len() == 43
                        && member
                            .contact
                            .as_ref()
                            .is_some_and(|address| address.id == profile.address.id)
                    {
                        profile.name = member.name.clone();
                        profile.room_peer = id.clone();
                        let _ = events.send(Event::FriendRequest { peer: id, profile });
                    }
                }
                InternalRoomEvent::Received(id, RoomMessage::FriendAccepted(mut profile)) => {
                    if let Some((member, _, _)) = peers.get(&id)
                        && profile.token.len() == 43
                        && member
                            .contact
                            .as_ref()
                            .is_some_and(|address| address.id == profile.address.id)
                    {
                        profile.name = member.name.clone();
                        profile.room_peer = id.clone();
                        let _ = events.send(Event::FriendAccepted { peer: id, profile });
                    }
                }
                InternalRoomEvent::Received(id, RoomMessage::Ring) => {
                    if let Some((member, _, _)) = peers.get(&id) {
                        let _ = events.send(Event::Ring {
                            peer: id,
                            name: member.name.clone(),
                            call_id: None,
                        });
                    }
                }
                InternalRoomEvent::Received(id, RoomMessage::CallSignal(signal)) => {
                    if signal.is_valid() && let Some((member, _, _)) = peers.get(&id) {
                        let event = if signal.outcome == CallOutcome::Ringing {
                            Event::Ring { peer: id, name: member.name.clone(), call_id: Some(signal.call_id) }
                        } else { Event::CallAnswered { peer: id, signal } };
                        let _ = events.send(event);
                    }
                }
                InternalRoomEvent::Received(id, RoomMessage::FriendDeclined) => {
                    let _ = events.send(Event::FriendDeclined { peer: id });
                }
                InternalRoomEvent::Received(id, RoomMessage::Roster(members))
                    if id == invite.host.id.to_string() && !is_host =>
                {
                    for member in members {
                        let id = member.address.id.to_string();
                        if id != own_id
                            && own_id > id
                            && !peers.contains_key(&id)
                            && connecting.insert(id)
                        {
                            connect_to_member(
                                endpoint.clone(),
                                member.address,
                                hello.clone(),
                                internal.clone(),
                            );
                        }
                    }
                }
                InternalRoomEvent::Disconnected(id, connection_id) => {
                    if peers
                        .get(&id)
                        .is_none_or(|(_, connection, _)| connection.stable_id() != connection_id)
                    {
                        continue;
                    }
                    viewers.remove(&id);
                    video_links.remove(&id);
                    if peers.remove(&id).is_some() {
                        let mut members = vec![own.clone()];
                        members.extend(peers.values().map(|(member, _, _)| member.clone()));
                        let _ = events.send(Event::Members(members.clone()));
                        if is_host {
                            broadcast_roster(&peers, &members);
                        }
                    }
                }
                InternalRoomEvent::Failed(id, error) => {
                    connecting.remove(&id);
                    let _ = events.send(Event::Status(error));
                }
                _ => {}
            },
            _ = refresh.tick() => {
                if is_host {
                    let mut members = vec![Member {
            structured_calls: true,
                        name: own.name.clone(),
                        address: endpoint.addr(),
                        presence: own.presence.clone(),
                        contact: own.contact.clone(),
                    }];
                    members.extend(peers.values().map(|(member, _, _)| member.clone()));
                    broadcast_roster(&peers, &members);
                } else if !peers.contains_key(&invite.host.id.to_string())
                    && connecting.insert(invite.host.id.to_string())
                {
                    connect_to_member(
                        endpoint.clone(),
                        invite.host.clone(),
                        hello.clone(),
                        internal.clone(),
                    );
                }
            }
        }
    }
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
    endpoint.close().await;
    Ok(())
}
trait WriteKey {
    fn write_all_sync(&mut self, bytes: &[u8]) -> std::io::Result<()>;
}
impl WriteKey for std::fs::File {
    fn write_all_sync(&mut self, bytes: &[u8]) -> std::io::Result<()> {
        std::io::Write::write_all(self, bytes)?;
        self.sync_all()
    }
}
fn broadcast_roster(
    peers: &BTreeMap<String, (Member, Connection, mpsc::Sender<RoomMessage>)>,
    members: &[Member],
) {
    for (_, _, sender) in peers.values() {
        let _ = sender.try_send(RoomMessage::Roster(members.to_vec()));
    }
}
fn connect_to_member(
    endpoint: Endpoint,
    address: EndpointAddr,
    hello: RoomMessage,
    internal: mpsc::Sender<InternalRoomEvent>,
) {
    tokio::spawn(async move {
        let id = address.id.to_string();
        let result = tokio::time::timeout(Duration::from_secs(12), async {
            let connection = endpoint.connect(address, ALPN).await?;
            establish_room_connection(connection, true, hello, internal.clone()).await
        })
        .await;
        let error = match result {
            Ok(Ok(())) => return,
            Ok(Err(error)) => format!("Подключение: {error:#}"),
            Err(_) => "Время подключения истекло".into(),
        };
        let _ = internal.send(InternalRoomEvent::Failed(id, error)).await;
    });
}
async fn establish_room_connection(
    connection: Connection,
    outgoing: bool,
    hello: RoomMessage,
    internal: mpsc::Sender<InternalRoomEvent>,
) -> Result<()> {
    let (mut send_stream, mut receive_stream) = if outgoing {
        connection.open_bi().await?
    } else {
        connection.accept_bi().await?
    };
    if outgoing {
        write_wire(&mut send_stream, &hello).await?;
    }
    let remote = read_wire(&mut receive_stream).await?;
    let (
        RoomMessage::Hello {
            secret: expected, ..
        },
        RoomMessage::Hello { secret, mut member },
    ) = (&hello, remote)
    else {
        bail!("Ожидалось приветствие");
    };
    ensure!(*expected == secret, "Приглашение не подходит к комнате");
    ensure!(
        member.address.id == connection.remote_id(),
        "Идентичность не совпала"
    );
    if !outgoing {
        write_wire(&mut send_stream, &hello).await?;
    }
    member.name = member.name.chars().take(40).collect();
    let id = connection.remote_id().to_string();
    let (sender, mut receiver) = mpsc::channel(128);
    let (accepted, admission) = tokio::sync::oneshot::channel();
    internal
        .send(InternalRoomEvent::Connected {
            member,
            connection: connection.clone(),
            sender,
            accepted,
        })
        .await?;
    if admission.await.is_err() {
        return Ok(());
    }
    tokio::spawn(async move {
        let reader = async {
            loop {
                let message = read_wire(&mut receive_stream).await?;
                internal
                    .send(InternalRoomEvent::Received(id.clone(), message))
                    .await?;
            }
            #[allow(unreachable_code)]
            Ok::<(), anyhow::Error>(())
        };
        let writer = async {
            while let Some(message) = receiver.recv().await {
                write_wire(&mut send_stream, &message).await?;
            }
            Ok::<(), anyhow::Error>(())
        };
        tokio::select! {
            _ = reader => {}
            _ = writer => {}
            _ = connection.closed() => {}
        }
        let _ = internal
            .send(InternalRoomEvent::Disconnected(id, connection.stable_id()))
            .await;
        connection.close(0u32.into(), b"link ended");
    });
    Ok(())
}
async fn write_wire(send_stream: &mut SendStream, value: &RoomMessage) -> Result<()> {
    let bytes = serde_json::to_vec(value)?;
    ensure!(
        bytes.len() <= MAX_CONTROL_PACKET_BYTES,
        "Слишком большой пакет"
    );
    send_stream.write_u32(bytes.len() as u32).await?;
    send_stream.write_all(&bytes).await?;
    Ok(())
}
async fn read_wire(receive_stream: &mut RecvStream) -> Result<RoomMessage> {
    let length = receive_stream.read_u32().await? as usize;
    ensure!(length <= MAX_CONTROL_PACKET_BYTES, "Слишком большой пакет");
    let mut bytes = vec![0; length];
    receive_stream.read_exact(&mut bytes).await?;
    Ok(serde_json::from_slice(&bytes)?)
}
pub fn timestamp() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
pub fn random_id() -> String {
    URL_SAFE_NO_PAD.encode(rand::random::<[u8; 16]>())
}
#[cfg(test)]
mod tests {
    use super::*;

    fn text_command(text: impl Into<String>) -> Command {
        Command::Text {
            text: text.into(),
            media: None,
            reply_to: None,
        }
    }
    #[test]
    fn readable_member_address_preserves_room_wire_format() {
        let address = EndpointAddr::new(SecretKey::generate().public());
        let member = Member {
            structured_calls: true,
            name: "Test member".into(),
            address: address.clone(),
            presence: Presence::default(),
            contact: None,
        };
        let serialized = serde_json::to_value(member).unwrap();
        assert!(serialized.get("addr").is_some());
        assert!(serialized.get("address").is_none());
        let restored: Member = serde_json::from_value(serialized).unwrap();
        assert_eq!(restored.address, address);
        let mut legacy = serde_json::to_value(restored).unwrap();
        legacy.as_object_mut().unwrap().remove("structured_calls");
        let legacy: Member = serde_json::from_value(legacy).unwrap();
        assert!(!legacy.structured_calls);
    }
    #[test]
    fn sticker_reaches_a_second_peer_without_installing_the_pack() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join(format!("sticker-room-test-{}", random_id()));
        let host_directory = root.join("host");
        let guest_directory = root.join("guest");
        std::fs::create_dir_all(&host_directory).unwrap();
        std::fs::create_dir_all(&guest_directory).unwrap();
        let host = start(host_directory, "Host".into(), None, true);
        let Event::Ready { invite, .. } =
            event_matching(&host, |event| matches!(event, Event::Ready { .. }))
        else {
            unreachable!()
        };
        let guest = start(guest_directory, "Guest".into(), Some(invite), true);
        event_matching(
            &host,
            |event| matches!(event, Event::Members(members) if members.len() == 2),
        );
        let png = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("assets/media/Stickers/Костёр/Огонёк с маршмеллоу.png");
        let sticker =
            crate::chat_media::ChatMedia::from_path(&png, crate::chat_media::MediaKind::Sticker)
                .unwrap();
        let fallback = sticker.fallback();
        host.commands
            .blocking_send(Command::Text {
                text: String::new(),
                media: Some(sticker.clone()),
                reply_to: None,
            })
            .unwrap();
        let Event::Message(received) = event_matching(
            &guest,
            |event| matches!(event, Event::Message(message) if message.text == fallback),
        ) else {
            unreachable!()
        };
        assert_eq!(received.media.as_ref(), Some(&sticker));
        let mut legacy = serde_json::to_value(received).unwrap();
        legacy.as_object_mut().unwrap().remove("media");
        let legacy = serde_json::from_value::<ChatMessage>(legacy).unwrap();
        assert_eq!(legacy.text, fallback);
        assert!(legacy.media.is_none());
    }

    #[test]
    fn oversized_message_does_not_disconnect_room() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join(format!("oversized-message-test-{}", random_id()));
        let host_directory = root.join("host");
        let guest_directory = root.join("guest");
        std::fs::create_dir_all(&host_directory).unwrap();
        std::fs::create_dir_all(&guest_directory).unwrap();
        let host = start(host_directory, "Host".into(), None, true);
        let Event::Ready { invite, .. } =
            event_matching(&host, |event| matches!(event, Event::Ready { .. }))
        else {
            unreachable!()
        };
        let guest = start(guest_directory, "Guest".into(), Some(invite), true);
        event_matching(
            &guest,
            |event| matches!(event, Event::Members(members) if members.len() == 2),
        );
        event_matching(
            &host,
            |event| matches!(event, Event::Members(members) if members.len() == 2),
        );
        host.commands
            .blocking_send(text_command("x".repeat(16_385)))
            .unwrap();
        event_matching(
            &host,
            |event| matches!(event, Event::Status(status) if status.contains("Сообщение слишком длинное")),
        );
        guest
            .commands
            .blocking_send(text_command("still connected"))
            .unwrap();
        event_matching(
            &host,
            |event| matches!(event, Event::Message(message) if message.text == "still connected"),
        );
        host.commands
            .blocking_send(text_command("reply after rejection"))
            .unwrap();
        event_matching(
            &guest,
            |event| matches!(event, Event::Message(message) if message.text == "reply after rejection"),
        );
    }

    #[test]
    fn a_reply_keeps_the_original_author_and_message_id_across_local_peers() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join(format!("reply-room-test-{}", random_id()));
        let host_directory = root.join("host");
        let guest_directory = root.join("guest");
        std::fs::create_dir_all(&host_directory).unwrap();
        std::fs::create_dir_all(&guest_directory).unwrap();
        let host = start(host_directory, "Одинаковый ник".into(), None, true);
        let Event::Ready { invite, .. } =
            event_matching(&host, |event| matches!(event, Event::Ready { .. }))
        else {
            unreachable!()
        };
        let guest = start(guest_directory, "Одинаковый ник".into(), Some(invite), true);
        event_matching(
            &host,
            |event| matches!(event, Event::Members(members) if members.len() == 2),
        );
        host.commands
            .blocking_send(text_command("Первое сообщение"))
            .unwrap();
        let Event::Message(original) = event_matching(
            &guest,
            |event| matches!(event, Event::Message(message) if message.text == "Первое сообщение"),
        ) else {
            unreachable!()
        };
        let reference = crate::chat_replies::ReplyReference::to_message(&original);
        assert!(reference.is_valid());
        let original_json = serde_json::to_value(&original).unwrap();
        assert!(original_json.get("reply_to").is_none());
        assert!(
            serde_json::from_value::<ChatMessage>(original_json.clone())
                .unwrap()
                .reply_to
                .is_none()
        );
        let mut malformed = original_json;
        malformed["reply_to"] = serde_json::json!({"author": 7, "message_id": []});
        assert!(
            serde_json::from_value::<ChatMessage>(malformed)
                .unwrap()
                .reply_to
                .is_none()
        );
        guest
            .commands
            .blocking_send(Command::Text {
                text: "Ответ".into(),
                media: None,
                reply_to: Some(reference.clone()),
            })
            .unwrap();
        let Event::Message(reply) = event_matching(
            &host,
            |event| matches!(event, Event::Message(message) if message.text == "Ответ"),
        ) else {
            unreachable!()
        };
        assert_ne!(original.author, reply.author);
        assert_eq!(original.name, reply.name);
        assert!(!reference.points_to(&reply.author, &original.id));
        assert_eq!(reply.reply_to, Some(reference));
    }
    fn event_matching(handle: &RoomHandle, predicate: impl Fn(&Event) -> bool) -> Event {
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        loop {
            assert!(
                std::time::Instant::now() < deadline,
                "Expected room event did not arrive"
            );
            if let Ok(event) = handle.events.recv_timeout(Duration::from_millis(200))
                && predicate(&event)
            {
                return event;
            }
        }
    }
    #[tokio::test]
    async fn discarded_link_does_not_emit_room_events() {
        let host = loopback_endpoint_builder()
            .unwrap()
            .alpns(vec![ALPN.to_vec()])
            .bind()
            .await
            .unwrap();
        let guest = loopback_endpoint_builder().unwrap().bind().await.unwrap();
        let hello = |endpoint: &Endpoint, name: &str| RoomMessage::Hello {
            secret: "local room".into(),
            member: Member {
                structured_calls: true,
                name: name.into(),
                address: endpoint.addr(),
                presence: Presence::default(),
                contact: None,
            },
        };
        let (events, mut incoming) = mpsc::channel(8);
        let host_addr = host.addr();
        let addresses: Vec<_> = host_addr.ip_addrs().collect();
        assert_eq!(addresses.len(), 1);
        assert!(addresses[0].ip().is_loopback());
        let host_hello = hello(&host, "Host");
        let handshake = tokio::spawn(async move {
            let connection = host.accept().await.unwrap().await.unwrap();
            establish_room_connection(connection, false, host_hello, events)
                .await
                .unwrap();
        });
        let connection = guest.connect(host_addr, ALPN).await.unwrap();
        let (mut send_stream, mut receive_stream) = connection.open_bi().await.unwrap();
        write_wire(&mut send_stream, &hello(&guest, "Guest"))
            .await
            .unwrap();
        assert!(matches!(
            read_wire(&mut receive_stream).await.unwrap(),
            RoomMessage::Hello { .. }
        ));
        let Some(InternalRoomEvent::Connected { accepted, .. }) = incoming.recv().await else {
            panic!("Expected a pending connection");
        };
        write_wire(
            &mut send_stream,
            &RoomMessage::Presence(Presence::default()),
        )
        .await
        .unwrap();
        // This is what the roster does with a second link for an already active key.
        drop(accepted);
        handshake.await.unwrap();
        assert!(
            tokio::time::timeout(Duration::from_secs(2), incoming.recv())
                .await
                .unwrap()
                .is_none()
        );
    }
    #[test]
    fn concurrent_guest_with_same_key_uses_one_roster_entry() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join(format!("room-rejoin-test-{}", random_id()));
        let host_settings = root.join("host");
        let guest_settings = root.join("guest");
        std::fs::create_dir_all(&host_settings).unwrap();
        std::fs::create_dir_all(&guest_settings).unwrap();
        let host = start(host_settings, "Host".into(), None, true);
        let Event::Ready { invite, .. } =
            event_matching(&host, |event| matches!(event, Event::Ready { .. }))
        else {
            unreachable!()
        };
        let first = start(
            guest_settings.clone(),
            "First guest".into(),
            Some(invite.clone()),
            true,
        );
        let Event::Ready { own_id, .. } =
            event_matching(&first, |event| matches!(event, Event::Ready { .. }))
        else {
            unreachable!()
        };
        event_matching(
            &host,
            |event| matches!(event, Event::Members(members) if members.len() == 2),
        );
        let reconnecting = start(guest_settings, "Returning guest".into(), Some(invite), true);
        let Event::Ready {
            own_id: rejoining_id,
            ..
        } = event_matching(&reconnecting, |event| matches!(event, Event::Ready { .. }))
        else {
            unreachable!()
        };
        assert_eq!(rejoining_id, own_id);
        first
            .commands
            .blocking_send(text_command("first link"))
            .unwrap();
        event_matching(&host, |event| match event {
            Event::Message(message) => message.author == own_id && message.text == "first link",
            Event::Members(members) => {
                assert!(members.len() <= 2, "A duplicate guest appeared");
                false
            }
            _ => false,
        });
        drop(first);
        event_matching(&host, |event| {
            let Event::Members(members) = event else {
                return false;
            };
            assert!(
                members.len() <= 2,
                "A duplicate guest appeared during reconnect"
            );
            members.iter().any(|member| {
                member.address.id.to_string() == own_id && member.name == "Returning guest"
            })
        });
        host.commands
            .blocking_send(text_command("host sees returning link"))
            .unwrap();
        event_matching(
            &reconnecting,
            |event| matches!(event, Event::Message(message) if message.text == "host sees returning link"),
        );
        reconnecting
            .commands
            .blocking_send(text_command("returning link"))
            .unwrap();
        event_matching(
            &host,
            |event| matches!(event, Event::Message(message) if message.author == own_id && message.text == "returning link"),
        );
    }
    #[test]
    fn room_friend_requests_presence_and_ringing() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join(format!("room-social-test-{}", random_id()));
        let alice_directory = root.join("a");
        let bob_directory = root.join("b");
        std::fs::create_dir_all(&alice_directory).unwrap();
        std::fs::create_dir_all(&bob_directory).unwrap();
        let alice = start(alice_directory, "Alice".into(), None, true);
        let Event::Ready {
            invite,
            own_id: alice_id,
        } = event_matching(&alice, |event| matches!(event, Event::Ready { .. }))
        else {
            unreachable!()
        };
        let bob = start(bob_directory, "Bob".into(), Some(invite), true);
        let Event::Ready { own_id: bob_id, .. } =
            event_matching(&bob, |event| matches!(event, Event::Ready { .. }))
        else {
            unreachable!()
        };
        event_matching(
            &alice,
            |event| matches!(event,Event::Members(members)if members.len()==2),
        );
        event_matching(
            &bob,
            |event| matches!(event,Event::Members(members)if members.len()==2),
        );
        let alice_contact = EndpointAddr::new(alice_id.parse().unwrap());
        let bob_contact = EndpointAddr::new(bob_id.parse().unwrap());
        alice
            .commands
            .blocking_send(Command::Contact(alice_contact.clone()))
            .unwrap();
        bob.commands
            .blocking_send(Command::Contact(bob_contact.clone()))
            .unwrap();
        event_matching(
            &alice,
            |event| matches!(event,Event::Members(members)if members.iter().any(|member|member.address.id.to_string()==bob_id&&member.contact.is_some())),
        );
        event_matching(
            &bob,
            |event| matches!(event,Event::Members(members)if members.iter().any(|member|member.address.id.to_string()==alice_id&&member.contact.is_some())),
        );
        let token = "a".repeat(43);
        alice
            .commands
            .blocking_send(Command::FriendRequest {
                peer: bob_id.clone(),
                profile: crate::contacts::Friend {
                    name: "Spoofed name".into(),
                    address: alice_contact,
                    room_peer: "spoof".into(),
                    token: token.clone(),
                },
            })
            .unwrap();
        let Event::FriendRequest { peer, profile } =
            event_matching(&bob, |event| matches!(event, Event::FriendRequest { .. }))
        else {
            unreachable!()
        };
        assert_eq!(peer, alice_id);
        assert_eq!(profile.name, "Alice");
        assert_eq!(profile.room_peer, alice_id);
        bob.commands
            .blocking_send(Command::FriendAccepted {
                peer: alice_id.clone(),
                profile: crate::contacts::Friend {
                    name: "Spoofed".into(),
                    address: bob_contact,
                    room_peer: "spoof".into(),
                    token: profile.token,
                },
            })
            .unwrap();
        let Event::FriendAccepted { peer, profile } = event_matching(&alice, |event| {
            matches!(event, Event::FriendAccepted { .. })
        }) else {
            unreachable!()
        };
        assert_eq!(peer, bob_id);
        assert_eq!(profile.name, "Bob");
        assert_eq!(profile.token, token);
        alice
            .commands
            .blocking_send(Command::Ring {
                call_id: random_id(),
            })
            .unwrap();
        let Event::Ring { name, call_id, .. } =
            event_matching(&bob, |event| matches!(event, Event::Ring { .. }))
        else {
            unreachable!()
        };
        assert_eq!(name, "Alice");
        let call_id = call_id.unwrap();
        let Event::OutgoingRoomCall {
            targets,
            call_id: outgoing_id,
        } = event_matching(&alice, |event| {
            matches!(event, Event::OutgoingRoomCall { .. })
        })
        else {
            unreachable!()
        };
        assert_eq!(outgoing_id, call_id);
        assert_eq!(targets.len(), 1);
        assert!(targets[0].structured_calls);
        bob.commands
            .blocking_send(Command::CallSignal {
                peer: alice_id.clone(),
                signal: CallSignal {
                    call_id: call_id.clone(),
                    outcome: CallOutcome::Declined,
                },
            })
            .unwrap();
        let Event::CallAnswered { peer, signal } =
            event_matching(&alice, |event| matches!(event, Event::CallAnswered { .. }))
        else {
            unreachable!()
        };
        assert_eq!(peer, bob_id);
        assert_eq!(signal.call_id, call_id);
        assert_eq!(signal.outcome, CallOutcome::Declined);
        bob.commands
            .blocking_send(Command::Presence(Presence {
                voice: true,
                sharing: true,
                system_audio: true,
                ..Default::default()
            }))
            .unwrap();
        event_matching(
            &alice,
            |event| matches!(event,Event::Members(members)if members.iter().any(|member|member.address.id.to_string()==bob_id&&member.presence.voice&&member.presence.sharing&&member.presence.system_audio)),
        );
    }
    #[test]
    fn room_identity_persists_across_rejoins_and_is_independent_of_nickname() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join(format!("room-identity-test-{}", random_id()));
        let host_settings = root.join("host");
        let guest_settings = root.join("guest");
        let fresh_settings = root.join("fresh");
        for settings in [&host_settings, &guest_settings, &fresh_settings] {
            std::fs::create_dir_all(settings).unwrap();
        }
        let host = start(host_settings, "Host".into(), None, true);
        let Event::Ready { invite, .. } =
            event_matching(&host, |event| matches!(event, Event::Ready { .. }))
        else {
            unreachable!()
        };
        let guest = start(
            guest_settings.clone(),
            "Guest".into(),
            Some(invite.clone()),
            true,
        );
        let Event::Ready { own_id, .. } =
            event_matching(&guest, |event| matches!(event, Event::Ready { .. }))
        else {
            unreachable!()
        };
        event_matching(
            &host,
            |event| matches!(event, Event::Members(members) if members.len() == 2),
        );
        let Event::ConnectionStatus(status) = event_matching(&host, |event| {
            matches!(event, Event::ConnectionStatus(status)
                if status.get(&own_id).is_some_and(|status| status.route == crate::connection_status::Route::Direct))
        }) else {
            unreachable!()
        };
        assert!(status[&own_id].round_trip.is_some());
        drop(guest);
        event_matching(
            &host,
            |event| matches!(event, Event::Members(members) if members.len() == 1),
        );
        event_matching(
            &host,
            |event| matches!(event, Event::ConnectionStatus(status) if status.is_empty()),
        );
        let rejoined = start(guest_settings, "Renamed".into(), Some(invite), true);
        let Event::Ready {
            own_id: rejoined_id,
            ..
        } = event_matching(&rejoined, |event| matches!(event, Event::Ready { .. }))
        else {
            unreachable!()
        };
        assert_eq!(rejoined_id, own_id);
        let Event::Members(members) = event_matching(
            &host,
            |event| matches!(event, Event::Members(members) if members.len() == 2),
        ) else {
            unreachable!()
        };
        assert_eq!(
            members
                .iter()
                .filter(|member| member.address.id.to_string() == rejoined_id)
                .count(),
            1
        );
        assert!(members.iter().any(|member| {
            member.address.id.to_string() == rejoined_id && member.name == "Renamed"
        }));
        let fresh = start(fresh_settings, "Renamed".into(), None, true);
        let Event::Ready {
            own_id: fresh_id, ..
        } = event_matching(&fresh, |event| matches!(event, Event::Ready { .. }))
        else {
            unreachable!()
        };
        assert_ne!(fresh_id, rejoined_id);
    }
    #[test]
    fn eleven_peers_form_mesh_and_exchange_messages() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join(format!("mesh-test-{}", random_id()));
        let directory = |index: usize| {
            let path = root.join(index.to_string());
            std::fs::create_dir_all(&path).unwrap();
            path
        };
        let host = start(directory(0), "Peer 0".into(), None, true);
        let invite = loop {
            match host.events.recv_timeout(Duration::from_secs(15)).unwrap() {
                Event::Ready { invite, .. } => break invite,
                Event::Status(error) if error.starts_with("Ошибка") => panic!("{error}"),
                _ => {}
            }
        };
        assert_eq!(
            Invite::parse(&invite.encode().unwrap()).unwrap().room_id(),
            invite.room_id()
        );
        let mut handles = vec![host];
        for index in 1..11 {
            handles.push(start(
                directory(index),
                format!("Peer {index}"),
                Some(invite.clone()),
                true,
            ));
        }
        let mut counts = vec![1; handles.len()];
        let deadline = std::time::Instant::now() + Duration::from_secs(35);
        while counts.iter().any(|&member_count| member_count != 11) {
            for (peer_index, handle) in handles.iter().enumerate() {
                while let Ok(event) = handle.events.try_recv() {
                    match event {
                        Event::Members(members) => counts[peer_index] = members.len(),
                        Event::Status(status) => eprintln!("peer {peer_index}: {status}"),
                        _ => {}
                    }
                }
            }
            assert!(
                std::time::Instant::now() < deadline,
                "Mesh did not converge: {counts:?}"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        for (peer_index, handle) in handles.iter().enumerate() {
            handle
                .commands
                .blocking_send(text_command(format!("hello-{peer_index}")))
                .unwrap();
        }
        let mut messages = vec![HashSet::new(); handles.len()];
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while messages.iter().any(|set| set.len() != 11) {
            for (peer_index, handle) in handles.iter().enumerate() {
                while let Ok(event) = handle.events.try_recv() {
                    if let Event::Message(message) = event {
                        messages[peer_index].insert(message.text);
                    }
                }
            }
            assert!(
                std::time::Instant::now() < deadline,
                "Missing messages: {:?}",
                messages
                    .iter()
                    .map(|message_set| message_set.len())
                    .collect::<Vec<_>>()
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        let packet = crate::voice_codec::VoiceEncoder::new()
            .unwrap()
            .encode(
                crate::voice_codec::VoiceHeader {
                    session: 42,
                    sequence: 0,
                },
                &[0; crate::voice_codec::FRAME_SAMPLES],
            )
            .unwrap();
        handles[0].audio.blocking_send(packet.clone()).unwrap();
        for handle in handles.iter().skip(1) {
            let (_, received) = handle
                .audio_events
                .recv_timeout(Duration::from_secs(5))
                .unwrap();
            assert_eq!(received, packet);
        }
        let payload: Vec<u8> = (0..2 * 1024 * 1024)
            .map(|peer_index| (peer_index % 251) as u8)
            .collect();
        let original = root.join("test attachment.bin");
        std::fs::write(&original, &payload).unwrap();
        handles[0]
            .commands
            .blocking_send(Command::Offer(original.clone()))
            .unwrap();
        let (author, attachment) = loop {
            match handles[1]
                .events
                .recv_timeout(Duration::from_secs(10))
                .unwrap()
            {
                Event::Message(message) if message.attachment.is_some() => {
                    break (message.author, message.attachment.unwrap());
                }
                Event::Status(status) => eprintln!("file: {status}"),
                _ => {}
            }
        };
        std::fs::write(original, b"changed after offer").unwrap();
        handles[1]
            .commands
            .blocking_send(Command::Download {
                peer: author,
                attachment: attachment.clone(),
            })
            .unwrap();
        let mut transfer: Option<std::sync::Arc<crate::file_transfer::TransferProgress>> = None;
        loop {
            match handles[1]
                .events
                .recv_timeout(Duration::from_secs(15))
                .unwrap()
            {
                Event::FileSaved { path, .. } => {
                    assert_eq!(std::fs::read(path).unwrap(), payload);
                    let snapshot = transfer.as_ref().unwrap().snapshot();
                    assert_eq!(
                        snapshot.phase,
                        crate::file_transfer::TransferPhase::Complete
                    );
                    assert_eq!(snapshot.received, payload.len() as u64);
                    break;
                }
                Event::DownloadStarted { progress, .. } => transfer = Some(progress),
                Event::Status(status) if status.starts_with("Ошибка скачивания") => {
                    panic!("{status}")
                }
                _ => {}
            }
        }
        handles[1]
            .commands
            .blocking_send(Command::VerifyFile(attachment.clone()))
            .unwrap();
        loop {
            if let Event::FileVerified { id, result } = handles[1]
                .events
                .recv_timeout(Duration::from_secs(10))
                .unwrap()
            {
                assert_eq!(id, attachment.id);
                assert!(result.is_ok(), "{result:?}");
                break;
            }
        }
        let host_id = invite.host.id.to_string();
        handles[1]
            .commands
            .blocking_send(Command::Watch {
                peer: host_id,
                enabled: true,
            })
            .unwrap();
        // Video transport: 4K metadata, ordered GOPs and sixty paced packets.
        let keyframe = crate::video::EncodedVideoPacket {
            session: 1,
            sequence: 0,
            timestamp: 0,
            width: 3840,
            height: 2160,
            keyframe: true,
            payload: Bytes::from_static(&[0, 0, 0, 1, 0x65, 1, 2]),
        }
        .pack()
        .unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        loop {
            handles[0].screen.blocking_send(keyframe.clone()).unwrap();
            if let Ok((_, packet)) = handles[1]
                .screen_events
                .recv_timeout(Duration::from_millis(100))
            {
                assert_eq!(packet, keyframe);
                break;
            }
            assert!(std::time::Instant::now() < deadline, "No keyframe received");
        }
        let mut received_video = 0;
        for sequence in 1..=60u64 {
            let frame = crate::video::EncodedVideoPacket {
                session: 1,
                sequence,
                timestamp: sequence * 1_000_000 / 60,
                width: 3840,
                height: 2160,
                keyframe: false,
                payload: Bytes::from_static(&[0, 0, 0, 1, 0x41, 3, 4]),
            }
            .pack()
            .unwrap();
            handles[0].screen.blocking_send(frame.clone()).unwrap();
            let (_, received) = handles[1]
                .screen_events
                .recv_timeout(Duration::from_secs(2))
                .unwrap();
            assert_eq!(received, frame);
            received_video += 1;
            std::thread::sleep(Duration::from_millis(16));
        }
        assert_eq!(received_video, 60);
        let mut sound = vec![0; 980];
        sound[..4].copy_from_slice(b"CFA2");
        let sound = Bytes::from(sound);
        handles[0]
            .system_audio
            .blocking_send(sound.clone())
            .unwrap();
        let (_, received) = handles[1]
            .system_audio_events
            .recv_timeout(Duration::from_secs(3))
            .unwrap();
        assert_eq!(received, sound);
        assert!(
            handles[2]
                .system_audio_events
                .recv_timeout(Duration::from_millis(150))
                .is_err(),
            "Audio leaked to a participant who is not watching"
        );
        let mut bad_invite = invite;
        bad_invite.secret = URL_SAFE_NO_PAD.encode(rand::random::<[u8; 32]>());
        let stranger = start(directory(99), "Wrong invite".into(), Some(bad_invite), true);
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while std::time::Instant::now() < deadline {
            while let Ok(event) = stranger.events.try_recv() {
                if let Event::Members(members) = event {
                    assert_eq!(members.len(), 1);
                }
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        drop(stranger);
        // The original host can leave; existing direct links must keep working.
        drop(handles.remove(0));
        handles[0]
            .commands
            .blocking_send(text_command("host-left"))
            .unwrap();
        let mut received = vec![false; handles.len()];
        let deadline = std::time::Instant::now() + Duration::from_secs(8);
        while received.iter().any(|got| !got) {
            for (peer_index, handle) in handles.iter().enumerate() {
                while let Ok(event) = handle.events.try_recv() {
                    if let Event::Message(message) = event
                        && message.text == "host-left"
                    {
                        received[peer_index] = true;
                    }
                }
            }
            assert!(
                std::time::Instant::now() < deadline,
                "Chat stopped after host left"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}
