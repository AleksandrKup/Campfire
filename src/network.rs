use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use bytes::Bytes;
use iroh::{
    Endpoint, EndpointAddr, SecretKey,
    endpoint::{Connection, RecvStream, SendStream, presets},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashSet},
    path::PathBuf,
    sync::mpsc as sync,
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    sync::mpsc,
};

const ALPN: &[u8] = b"campfire/room/2";
const MAX_CONTROL: usize = 256 * 1024;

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
    pub name: String,
    pub addr: EndpointAddr,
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
}

#[derive(Clone, Serialize, Deserialize)]
enum Wire {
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
}

pub enum Command {
    Text(String),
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
    Ring,
    Download {
        peer: String,
        attachment: crate::files::Attachment,
    },
    Stop,
}

pub enum Event {
    Ready {
        invite: Invite,
        own_id: String,
    },
    Members(Vec<Member>),
    Message(ChatMessage),
    Status(String),
    FileSaved {
        id: String,
        path: PathBuf,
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
    },
    FriendDeclined {
        peer: String,
    },
}

pub struct Handle {
    pub commands: mpsc::Sender<Command>,
    pub events: sync::Receiver<Event>,
    pub audio: mpsc::Sender<Bytes>,
    pub audio_events: sync::Receiver<(String, Bytes)>,
    pub system_audio: mpsc::Sender<Bytes>,
    pub system_audio_events: sync::Receiver<(String, Bytes)>,
    pub screen: mpsc::Sender<Bytes>,
    pub screen_events: sync::Receiver<(String, Bytes)>,
}

impl Drop for Handle {
    fn drop(&mut self) {
        let _ = self.commands.try_send(Command::Stop);
    }
}

enum Internal {
    Connected {
        member: Member,
        connection: Connection,
        sender: mpsc::Sender<Wire>,
        accepted: tokio::sync::oneshot::Sender<()>,
    },
    Received(String, Wire),
    Disconnected(String, usize),
    Failed(String, String),
    Prepared(crate::files::Attachment),
}

struct Channels {
    commands: mpsc::Receiver<Command>,
    events: sync::Sender<Event>,
    audio: mpsc::Receiver<Bytes>,
    audio_events: sync::SyncSender<(String, Bytes)>,
    system_audio: mpsc::Receiver<Bytes>,
    system_audio_events: sync::SyncSender<(String, Bytes)>,
    screen: mpsc::Receiver<Bytes>,
    screen_events: sync::SyncSender<(String, Bytes)>,
}

pub fn start(settings: PathBuf, name: String, invite: Option<Invite>, local: bool) -> Handle {
    let (commands, rx) = mpsc::channel(64);
    let (events, events_rx) = sync::channel();
    let (audio, audio_rx) = mpsc::channel(8);
    let (audio_events, audio_events_rx) = sync::sync_channel(128);
    let (system_audio, system_audio_rx) = mpsc::channel(16);
    let (system_audio_events, system_audio_events_rx) = sync::sync_channel(256);
    let (screen, screen_rx) = mpsc::channel(8);
    let (screen_events, screen_events_rx) = sync::sync_channel(64);
    std::thread::spawn(move || {
        let result = (|| -> Result<()> {
            let runtime = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()?;
            runtime.block_on(run(
                settings,
                name,
                invite,
                local,
                Channels {
                    commands: rx,
                    events: events.clone(),
                    audio: audio_rx,
                    audio_events,
                    system_audio: system_audio_rx,
                    system_audio_events,
                    screen: screen_rx,
                    screen_events,
                },
            ))
        })();
        if let Err(error) = result {
            let _ = events.send(Event::Status(format!("Ошибка сети: {error:#}")));
        }
    });
    Handle {
        commands,
        events: events_rx,
        audio,
        audio_events: audio_events_rx,
        system_audio,
        system_audio_events: system_audio_events_rx,
        screen,
        screen_events: screen_events_rx,
    }
}

async fn run(
    settings: PathBuf,
    name: String,
    initial: Option<Invite>,
    local: bool,
    channels: Channels,
) -> Result<()> {
    let Channels {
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
        Endpoint::builder(presets::Minimal)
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
        name: name.chars().take(40).collect(),
        addr: endpoint.addr(),
        presence: Presence::default(),
        contact: None,
    };
    let own_id = endpoint.id().to_string();
    let is_host = initial.as_ref().is_none_or(|i| i.host.id == endpoint.id());
    let mut invite = initial.unwrap_or_else(|| Invite {
        version: 1,
        host: endpoint.addr(),
        secret: URL_SAFE_NO_PAD.encode(rand::random::<[u8; 32]>()),
        name: default_room_name(),
    });
    if is_host {
        invite.host = endpoint.addr();
    }
    let hello = Wire::Hello {
        secret: invite.secret.clone(),
        member: own.clone(),
    };
    let (internal, mut incoming) = mpsc::channel(256);
    let mut peers: BTreeMap<String, (Member, Connection, mpsc::Sender<Wire>)> = BTreeMap::new();
    let mut connecting = HashSet::new();
    let registry = crate::files::Registry::default();
    let mut viewers = HashSet::new();
    let mut video_links = std::collections::HashMap::new();
    let files_root = settings
        .parent()
        .context("Не найдена DataCampfire")?
        .join("Files");
    crate::files::restore(&files_root, &registry).await?;
    if !is_host {
        connecting.insert(invite.host.id.to_string());
        dial(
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
    loop {
        tokio::select! {
            Some(packet)=system_audio.recv()=>{
                for id in &viewers {if let Some((_,connection,_))=peers.get(id){let _=connection.send_datagram(packet.clone());}}
            },
            Some(frame)=screen.recv()=>{
                for id in &viewers {if let Some(tx)=video_links.get(id) {let _=tokio::sync::broadcast::Sender::<Bytes>::send(tx,frame.clone());}}
                let _=screen_events.try_send((own_id.clone(),frame));
            },
            Some(packet) = audio.recv() => {
                for (_,connection,_) in peers.values() { let _ = connection.send_datagram(packet.clone()); }
            },
            command = commands.recv() => match command {
                Some(Command::Text(text)) => {
                    ensure!(text.len() <= 16_384, "Сообщение слишком длинное");
                    if text.trim().is_empty() { continue; }
                    let message = ChatMessage { id: random_id(), author: own_id.clone(), name: own.name.clone(), text, timestamp: timestamp(), attachment:None };
                    for (_, _, tx) in peers.values() {
                        if tx.try_send(Wire::Text(message.clone())).is_err() {
                            let _ = events.send(Event::Status("Очередь отправки заполнена: сообщение могло не дойти".into()));
                        }
                    }
                    let _ = events.send(Event::Message(message));
                }
                Some(Command::Offer(path)) => {
                    let registry=registry.clone();let root=files_root.clone();let tx=internal.clone();let events=events.clone();
                    tokio::spawn(async move {
                        match crate::files::prepare(path,root,registry).await {
                            Ok(attachment)=>{let _=tx.send(Internal::Prepared(attachment)).await;},
                            Err(error)=>{let _=events.send(Event::Status(format!("Файл не отправлен: {error:#}")));},
                        }
                    });
                }
                Some(Command::Watch {peer,enabled})=>{
                    if let Some((_,_,tx))=peers.get(&peer) {let _=tx.try_send(Wire::Watch(enabled));}
                }
                Some(Command::Presence(presence))=>{
                    own.presence=presence.clone();
                    for (_,_,tx) in peers.values(){let _=tx.try_send(Wire::Presence(presence.clone()));}
                    let mut members=vec![own.clone()];members.extend(peers.values().map(|(m,_,_)|m.clone()));
                    let _=events.send(Event::Members(members));
                }
                Some(Command::Contact(addr))=>{
                    own.contact=Some(addr.clone());for (_,_,tx)in peers.values(){let _=tx.try_send(Wire::Contact(addr.clone()));}
                }
                Some(Command::FriendRequest{peer,profile})=>{if let Some((_,_,tx))=peers.get(&peer){let _=tx.try_send(Wire::FriendRequest(profile));}}
                Some(Command::FriendAccepted{peer,profile})=>{if let Some((_,_,tx))=peers.get(&peer){let _=tx.try_send(Wire::FriendAccepted(profile));}}
                Some(Command::FriendDeclined{peer})=>{if let Some((_,_,tx))=peers.get(&peer){let _=tx.try_send(Wire::FriendDeclined);}}
                Some(Command::Ring)=>{for(_,_,tx)in peers.values(){let _=tx.try_send(Wire::Ring);}}
                Some(Command::Download {peer,attachment}) => {
                    if let Some((_,connection,_))=peers.get(&peer) {
                        let connection=connection.clone();let root=files_root.clone();let events=events.clone();
                        tokio::spawn(async move {
                            let id=attachment.id.clone();
                            match crate::files::download(connection,attachment,root).await {
                                Ok(path)=>{let _=events.send(Event::FileSaved {id,path});},
                                Err(error)=>{let _=events.send(Event::Status(format!("Ошибка скачивания: {error:#}")));},
                            }
                        });
                    } else {let _=events.send(Event::Status("Отправитель файла сейчас не в сети".into()));}
                }
                Some(Command::Stop) | None => break,
            },
            Some(inc) = endpoint.accept() => {
                let hello = hello.clone(); let tx = internal.clone();
                tokio::spawn(async move {
                    match tokio::time::timeout(Duration::from_secs(12), async {
                        let conn = inc.await?;
                        setup(conn, false, hello, tx.clone()).await
                    }).await {
                        Ok(Ok(())) => {},
                        Ok(Err(error)) => { let _ = tx.send(Internal::Failed(String::new(), format!("Входящее соединение: {error:#}"))).await; },
                        Err(_) => {},
                    }
                });
            },
            Some(event) = incoming.recv() => match event {
                Internal::Connected { member, connection, sender, accepted } => {
                    let id = member.addr.id.to_string();
                    connecting.remove(&id);
                    if peers.contains_key(&id) { connection.close(0u32.into(), b"duplicate"); continue; }
                    // Start reading control messages only for the connection kept in the roster.
                    if accepted.send(()).is_err() {
                        connection.close(0u32.into(), b"setup cancelled");
                        continue;
                    }
                    crate::files::serve(connection.clone(),registry.clone());
                    let (video_tx,video_rx)=tokio::sync::broadcast::channel(16);
                    crate::video_wire::send(connection.clone(),video_rx);
                    crate::video_wire::receive(connection.clone(),id.clone(),screen_events.clone());
                    video_links.insert(id.clone(),video_tx);
                    let audio_conn = connection.clone();
                    let audio_tx = audio_events.clone();
                    let audio_id = id.clone();
                    let system_tx=system_audio_events.clone();
                    tokio::spawn(async move {
                        while let Ok(packet) = audio_conn.read_datagram().await {
                            if packet.len() == 656 { let _ = audio_tx.try_send((audio_id.clone(),packet)); }
                            else if packet.len()==980 && &packet[..4]==b"CFA2" {let _=system_tx.try_send((audio_id.clone(),packet));}
                        }
                    });
                    let _=sender.try_send(Wire::Presence(own.presence.clone()));
                    if let Some(addr)=&own.contact{let _=sender.try_send(Wire::Contact(addr.clone()));}
                    peers.insert(id, (member, connection, sender));
                    let mut members = vec![own.clone()];
                    members.extend(peers.values().map(|(m,_,_)|m.clone()));
                    let _ = events.send(Event::Members(members.clone()));
                    if is_host { broadcast_roster(&peers, &members); }
                }
                Internal::Received(id, Wire::Text(mut message)) => {
                    if let Some((member,_,_)) = peers.get(&id)
                        && message.text.len() <= 16_384 && message.id.len() <= 64 && message.attachment.as_ref().is_none_or(|a|crate::files::valid_id(&a.id) && a.name.len()<1024 && a.sha256.len()==64) {
                            message.author = id; message.name = member.name.clone();
                            let _ = events.send(Event::Message(message));
                        }
                }
                Internal::Prepared(attachment)=>{
                    let message=ChatMessage {id:random_id(),author:own_id.clone(),name:own.name.clone(),text:String::new(),timestamp:timestamp(),attachment:Some(attachment)};
                    for (_,_,tx) in peers.values() {let _=tx.try_send(Wire::Text(message.clone()));}
                    let _=events.send(Event::Message(message));
                }
                Internal::Received(id,Wire::Watch(watch))=>{if watch {viewers.insert(id);}else{viewers.remove(&id);}},
                Internal::Received(id,Wire::Presence(presence))=>{
                    if let Some((member,_,_))=peers.get_mut(&id){member.presence=presence;}
                    let mut members=vec![own.clone()];members.extend(peers.values().map(|(m,_,_)|m.clone()));
                    let _=events.send(Event::Members(members));
                }
                Internal::Received(id,Wire::Contact(addr))=>{
                    if let Some((member,_,_))=peers.get_mut(&id){member.contact=Some(addr);}
                    let mut members=vec![own.clone()];members.extend(peers.values().map(|(m,_,_)|m.clone()));let _=events.send(Event::Members(members));
                }
                Internal::Received(id,Wire::FriendRequest(mut profile))=>{
                    if let Some((member,_,_))=peers.get(&id) && profile.token.len()==43 && member.contact.as_ref().is_some_and(|addr|addr.id==profile.addr.id){profile.name=member.name.clone();profile.room_peer=id.clone();let _=events.send(Event::FriendRequest{peer:id,profile});}
                }
                Internal::Received(id,Wire::FriendAccepted(mut profile))=>{
                    if let Some((member,_,_))=peers.get(&id) && profile.token.len()==43 && member.contact.as_ref().is_some_and(|addr|addr.id==profile.addr.id){profile.name=member.name.clone();profile.room_peer=id.clone();let _=events.send(Event::FriendAccepted{peer:id,profile});}
                }
                Internal::Received(id,Wire::Ring)=>{if let Some((member,_,_))=peers.get(&id){let _=events.send(Event::Ring{peer:id,name:member.name.clone()});}}
                Internal::Received(id,Wire::FriendDeclined)=>{let _=events.send(Event::FriendDeclined{peer:id});}
                Internal::Received(id, Wire::Roster(members)) if id == invite.host.id.to_string() && !is_host => {
                    for member in members {
                        let id = member.addr.id.to_string();
                        if id != own_id && own_id > id && !peers.contains_key(&id) && connecting.insert(id) {
                            dial(endpoint.clone(), member.addr, hello.clone(), internal.clone());
                        }
                    }
                }
                Internal::Disconnected(id,connection_id) => {
                    if peers.get(&id).is_none_or(|(_,c,_)|c.stable_id()!=connection_id) {continue;}
                    viewers.remove(&id);video_links.remove(&id);
                    if peers.remove(&id).is_some() {
                        let mut members = vec![own.clone()];
                        members.extend(peers.values().map(|(m,_,_)|m.clone()));
                        let _ = events.send(Event::Members(members.clone()));
                        if is_host { broadcast_roster(&peers, &members); }
                    }
                }
                Internal::Failed(id, error) => { connecting.remove(&id); let _ = events.send(Event::Status(error)); }
                _ => {},
            },
            _ = refresh.tick() => {
                if is_host {
                    let mut members = vec![Member { name: own.name.clone(), addr: endpoint.addr(),presence:own.presence.clone(),contact:own.contact.clone() }];
                    members.extend(peers.values().map(|(m,_,_)|m.clone()));
                    broadcast_roster(&peers, &members);
                } else if !peers.contains_key(&invite.host.id.to_string()) && connecting.insert(invite.host.id.to_string()) {
                    dial(endpoint.clone(), invite.host.clone(), hello.clone(), internal.clone());
                }
            },
        }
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
    peers: &BTreeMap<String, (Member, Connection, mpsc::Sender<Wire>)>,
    members: &[Member],
) {
    for (_, _, tx) in peers.values() {
        let _ = tx.try_send(Wire::Roster(members.to_vec()));
    }
}

fn dial(endpoint: Endpoint, addr: EndpointAddr, hello: Wire, internal: mpsc::Sender<Internal>) {
    tokio::spawn(async move {
        let id = addr.id.to_string();
        let result = tokio::time::timeout(Duration::from_secs(12), async {
            let conn = endpoint.connect(addr, ALPN).await?;
            setup(conn, true, hello, internal.clone()).await
        })
        .await;
        let error = match result {
            Ok(Ok(())) => return,
            Ok(Err(e)) => format!("Подключение: {e:#}"),
            Err(_) => "Время подключения истекло".into(),
        };
        let _ = internal.send(Internal::Failed(id, error)).await;
    });
}

async fn setup(
    conn: Connection,
    outgoing: bool,
    hello: Wire,
    internal: mpsc::Sender<Internal>,
) -> Result<()> {
    let (mut send, mut recv) = if outgoing {
        conn.open_bi().await?
    } else {
        conn.accept_bi().await?
    };
    if outgoing {
        write_wire(&mut send, &hello).await?;
    }
    let remote = read_wire(&mut recv).await?;
    let (
        Wire::Hello {
            secret: expected, ..
        },
        Wire::Hello { secret, mut member },
    ) = (&hello, remote)
    else {
        bail!("Ожидалось приветствие");
    };
    ensure!(*expected == secret, "Приглашение не подходит к комнате");
    ensure!(
        member.addr.id == conn.remote_id(),
        "Идентичность не совпала"
    );
    if !outgoing {
        write_wire(&mut send, &hello).await?;
    }
    member.name = member.name.chars().take(40).collect();
    let id = conn.remote_id().to_string();
    let (tx, mut rx) = mpsc::channel(128);
    let (accepted, admission) = tokio::sync::oneshot::channel();
    internal
        .send(Internal::Connected {
            member,
            connection: conn.clone(),
            sender: tx,
            accepted,
        })
        .await?;
    if admission.await.is_err() {
        return Ok(());
    }
    tokio::spawn(async move {
        let reader = async {
            loop {
                let msg = read_wire(&mut recv).await?;
                internal.send(Internal::Received(id.clone(), msg)).await?;
            }
            #[allow(unreachable_code)]
            Ok::<(), anyhow::Error>(())
        };
        let writer = async {
            while let Some(msg) = rx.recv().await {
                write_wire(&mut send, &msg).await?;
            }
            Ok::<(), anyhow::Error>(())
        };
        tokio::select! { _ = reader => {}, _ = writer => {}, _ = conn.closed() => {} }
        let _ = internal
            .send(Internal::Disconnected(id, conn.stable_id()))
            .await;
        conn.close(0u32.into(), b"link ended");
    });
    Ok(())
}

async fn write_wire(send: &mut SendStream, value: &Wire) -> Result<()> {
    let bytes = serde_json::to_vec(value)?;
    ensure!(bytes.len() <= MAX_CONTROL, "Слишком большой пакет");
    send.write_u32(bytes.len() as u32).await?;
    send.write_all(&bytes).await?;
    Ok(())
}

async fn read_wire(recv: &mut RecvStream) -> Result<Wire> {
    let len = recv.read_u32().await? as usize;
    ensure!(len <= MAX_CONTROL, "Слишком большой пакет");
    let mut bytes = vec![0; len];
    recv.read_exact(&mut bytes).await?;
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

    fn event_matching(handle: &Handle, predicate: impl Fn(&Event) -> bool) -> Event {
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
        let host = Endpoint::builder(presets::Minimal)
            .alpns(vec![ALPN.to_vec()])
            .bind()
            .await
            .unwrap();
        let guest = Endpoint::builder(presets::Minimal).bind().await.unwrap();
        let hello = |endpoint: &Endpoint, name: &str| Wire::Hello {
            secret: "local room".into(),
            member: Member {
                name: name.into(),
                addr: endpoint.addr(),
                presence: Presence::default(),
                contact: None,
            },
        };
        let (events, mut incoming) = mpsc::channel(8);
        let host_addr = host.addr();
        let host_hello = hello(&host, "Host");
        let handshake = tokio::spawn(async move {
            let connection = host.accept().await.unwrap().await.unwrap();
            setup(connection, false, host_hello, events).await.unwrap();
        });

        let connection = guest.connect(host_addr, ALPN).await.unwrap();
        let (mut send, mut recv) = connection.open_bi().await.unwrap();
        write_wire(&mut send, &hello(&guest, "Guest"))
            .await
            .unwrap();
        assert!(matches!(
            read_wire(&mut recv).await.unwrap(),
            Wire::Hello { .. }
        ));
        let Some(Internal::Connected { accepted, .. }) = incoming.recv().await else {
            panic!("Expected a pending connection");
        };
        write_wire(&mut send, &Wire::Presence(Presence::default()))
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
            .blocking_send(Command::Text("first link".into()))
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
                member.addr.id.to_string() == own_id && member.name == "Returning guest"
            })
        });
        host.commands
            .blocking_send(Command::Text("host sees returning link".into()))
            .unwrap();
        event_matching(
            &reconnecting,
            |event| matches!(event, Event::Message(message) if message.text == "host sees returning link"),
        );
        reconnecting
            .commands
            .blocking_send(Command::Text("returning link".into()))
            .unwrap();
        event_matching(&host, |event| {
            matches!(event, Event::Message(message)
                if message.author == own_id && message.text == "returning link")
        });
    }

    #[test]
    fn room_friend_requests_presence_and_ringing() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join(format!("room-social-test-{}", random_id()));
        let a_dir = root.join("a");
        let b_dir = root.join("b");
        std::fs::create_dir_all(&a_dir).unwrap();
        std::fs::create_dir_all(&b_dir).unwrap();
        let a = start(a_dir, "Alice".into(), None, true);
        let Event::Ready {
            invite,
            own_id: a_id,
        } = event_matching(&a, |event| matches!(event, Event::Ready { .. }))
        else {
            unreachable!()
        };
        let b = start(b_dir, "Bob".into(), Some(invite), true);
        let Event::Ready { own_id: b_id, .. } =
            event_matching(&b, |event| matches!(event, Event::Ready { .. }))
        else {
            unreachable!()
        };
        event_matching(
            &a,
            |event| matches!(event,Event::Members(members)if members.len()==2),
        );
        event_matching(
            &b,
            |event| matches!(event,Event::Members(members)if members.len()==2),
        );
        let a_contact = EndpointAddr::new(a_id.parse().unwrap());
        let b_contact = EndpointAddr::new(b_id.parse().unwrap());
        a.commands
            .blocking_send(Command::Contact(a_contact.clone()))
            .unwrap();
        b.commands
            .blocking_send(Command::Contact(b_contact.clone()))
            .unwrap();
        event_matching(
            &a,
            |event| matches!(event,Event::Members(members)if members.iter().any(|m|m.addr.id.to_string()==b_id&&m.contact.is_some())),
        );
        event_matching(
            &b,
            |event| matches!(event,Event::Members(members)if members.iter().any(|m|m.addr.id.to_string()==a_id&&m.contact.is_some())),
        );
        let token = "a".repeat(43);
        a.commands
            .blocking_send(Command::FriendRequest {
                peer: b_id.clone(),
                profile: crate::contacts::Friend {
                    name: "Spoofed name".into(),
                    addr: a_contact,
                    room_peer: "spoof".into(),
                    token: token.clone(),
                },
            })
            .unwrap();
        let Event::FriendRequest { peer, profile } =
            event_matching(&b, |event| matches!(event, Event::FriendRequest { .. }))
        else {
            unreachable!()
        };
        assert_eq!(peer, a_id);
        assert_eq!(profile.name, "Alice");
        assert_eq!(profile.room_peer, a_id);
        b.commands
            .blocking_send(Command::FriendAccepted {
                peer: a_id.clone(),
                profile: crate::contacts::Friend {
                    name: "Spoofed".into(),
                    addr: b_contact,
                    room_peer: "spoof".into(),
                    token: profile.token,
                },
            })
            .unwrap();
        let Event::FriendAccepted { peer, profile } =
            event_matching(&a, |event| matches!(event, Event::FriendAccepted { .. }))
        else {
            unreachable!()
        };
        assert_eq!(peer, b_id);
        assert_eq!(profile.name, "Bob");
        assert_eq!(profile.token, token);
        a.commands.blocking_send(Command::Ring).unwrap();
        let Event::Ring { name, .. } =
            event_matching(&b, |event| matches!(event, Event::Ring { .. }))
        else {
            unreachable!()
        };
        assert_eq!(name, "Alice");
        b.commands
            .blocking_send(Command::Presence(Presence {
                voice: true,
                sharing: true,
                system_audio: true,
                ..Default::default()
            }))
            .unwrap();
        event_matching(
            &a,
            |event| matches!(event,Event::Members(members)if members.iter().any(|m|m.addr.id.to_string()==b_id&&m.presence.voice&&m.presence.sharing&&m.presence.system_audio)),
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

        drop(guest);
        event_matching(
            &host,
            |event| matches!(event, Event::Members(members) if members.len() == 1),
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
                .filter(|member| member.addr.id.to_string() == rejoined_id)
                .count(),
            1
        );
        assert!(members.iter().any(|member| {
            member.addr.id.to_string() == rejoined_id && member.name == "Renamed"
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
        while counts.iter().any(|&n| n != 11) {
            for (i, handle) in handles.iter().enumerate() {
                while let Ok(event) = handle.events.try_recv() {
                    match event {
                        Event::Members(members) => counts[i] = members.len(),
                        Event::Status(status) => eprintln!("peer {i}: {status}"),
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
        for (i, handle) in handles.iter().enumerate() {
            handle
                .commands
                .blocking_send(Command::Text(format!("hello-{i}")))
                .unwrap();
        }
        let mut messages = vec![HashSet::new(); handles.len()];
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while messages.iter().any(|set| set.len() != 11) {
            for (i, handle) in handles.iter().enumerate() {
                while let Ok(event) = handle.events.try_recv() {
                    if let Event::Message(message) = event {
                        messages[i].insert(message.text);
                    }
                }
            }
            assert!(
                std::time::Instant::now() < deadline,
                "Missing messages: {:?}",
                messages.iter().map(|s| s.len()).collect::<Vec<_>>()
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        let packet = Bytes::from(vec![0x5a; 656]);
        handles[0].audio.blocking_send(packet.clone()).unwrap();
        for handle in handles.iter().skip(1) {
            let (_, received) = handle
                .audio_events
                .recv_timeout(Duration::from_secs(5))
                .unwrap();
            assert_eq!(received, packet);
        }
        let payload: Vec<u8> = (0..2 * 1024 * 1024).map(|i| (i % 251) as u8).collect();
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
                attachment,
            })
            .unwrap();
        loop {
            match handles[1]
                .events
                .recv_timeout(Duration::from_secs(15))
                .unwrap()
            {
                Event::FileSaved { path, .. } => {
                    assert_eq!(std::fs::read(path).unwrap(), payload);
                    break;
                }
                Event::Status(status) if status.starts_with("Ошибка скачивания") => {
                    panic!("{status}")
                }
                _ => {}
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
        let keyframe = crate::video::Packet {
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
            let frame = crate::video::Packet {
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
            .blocking_send(Command::Text("host-left".into()))
            .unwrap();
        let mut received = vec![false; handles.len()];
        let deadline = std::time::Instant::now() + Duration::from_secs(8);
        while received.iter().any(|got| !got) {
            for (i, handle) in handles.iter().enumerate() {
                while let Ok(event) = handle.events.try_recv() {
                    if let Event::Message(message) = event
                        && message.text == "host-left"
                    {
                        received[i] = true;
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
