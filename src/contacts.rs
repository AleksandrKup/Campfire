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
const ALPN: &[u8] = b"campfire/contacts/1";

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Friend {
    pub name: String,
    pub addr: EndpointAddr,
    pub room_peer: String,
    pub token: String,
}
pub enum Command {
    Friends(Vec<Friend>),
    Name(String),
    Call {
        friend: String,
        invite: crate::network::Invite,
    },
    Answer {
        friend: String,
        accepted: bool,
    },
    Stop,
}
pub enum Event {
    Ready(EndpointAddr),
    Online {
        id: String,
        online: bool,
        name: String,
        addr: Option<EndpointAddr>,
    },
    Call {
        id: String,
        name: String,
        invite: crate::network::Invite,
    },
    Answer {
        id: String,
        accepted: bool,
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
enum Body {
    Ping,
    Call(crate::network::Invite),
    Answer(bool),
}
#[derive(Serialize, Deserialize)]
struct Request {
    token: String,
    body: Body,
}
#[derive(Serialize, Deserialize)]
struct Reply {
    name: String,
    addr: EndpointAddr,
}
enum Update {
    Seen {
        id: String,
        name: String,
        addr: Option<EndpointAddr>,
    },
}

pub fn start(directory: PathBuf, name: String, friends: Vec<Friend>, local: bool) -> Service {
    let (commands, rx) = channel::channel(64);
    let (events, event_rx) = mpsc::channel();
    std::thread::spawn(move || {
        let result = (|| -> Result<()> {
            let runtime = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()?;
            runtime.block_on(run(directory, name, friends, local, rx, events.clone()))
        })();
        if let Err(error) = result {
            eprintln!("contacts: {error:#}");
            let _ = events.send(Event::Status("Не удалось подключить список друзей".into()));
        }
    });
    Service {
        commands,
        events: event_rx,
    }
}
async fn run(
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
        Endpoint::builder(presets::Minimal)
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
            command=commands.recv()=>match command {
                Some(Command::Friends(list))=>*friends.write().await=list,
                Some(Command::Name(name))=>*profile.write().await=name.chars().take(40).collect(),
                Some(Command::Call{friend,invite})=>{
                    if let Some(friend)=friends.read().await.iter().find(|f|f.addr.id.to_string()==friend).cloned(){
                        let endpoint=endpoint.clone();let events=events.clone();tokio::spawn(async move{if exchange(&endpoint,&friend,Body::Call(invite)).await.is_err(){let _=events.send(Event::Status(format!("{} сейчас недоступен",friend.name)));}});
                    }
                },
                Some(Command::Answer{friend,accepted})=>{
                    if let Some(friend)=friends.read().await.iter().find(|f|f.addr.id.to_string()==friend).cloned(){let endpoint=endpoint.clone();tokio::spawn(async move{let _=exchange(&endpoint,&friend,Body::Answer(accepted)).await;});}
                },
                Some(Command::Stop)|None=>break,
            },
            Some(incoming)=endpoint.accept()=>{
                let friends=friends.clone();let profile=profile.clone();let endpoint=endpoint.clone();let events=events.clone();let update=update.clone();
                tokio::spawn(async move{let _=tokio::time::timeout(Duration::from_secs(4),async{
                    let connection=incoming.await?;let remote=connection.remote_id().to_string();
                    let(mut send,mut recv)=connection.accept_bi().await?;
                    let request:Request=read(&mut recv).await?;
                    let friend=friends.read().await.iter().find(|f|f.addr.id.to_string()==remote&&f.token==request.token).cloned().context("Неизвестный друг")?;
                    write(&mut send,&Reply{name:profile.read().await.clone(),addr:endpoint.addr()}).await?;send.finish()?;
                    let _=update.send(Update::Seen{id:remote.clone(),name:friend.name.clone(),addr:None}).await;
                    match request.body{
                        Body::Ping=>{},
                        Body::Call(invite)=>{ensure!(invite.secret.len()==43&&invite.version==1,"Неверное приглашение");let _=events.send(Event::Call{id:remote,name:friend.name,invite});},
                        Body::Answer(accepted)=>{let _=events.send(Event::Answer{id:remote,accepted});},
                    }
                    let _=tokio::time::timeout(Duration::from_secs(1),send.stopped()).await;
                    connection.close(0u32.into(),b"done");Ok::<(),anyhow::Error>(())
                }).await;});
            },
            Some(Update::Seen{id,name,addr})=updates.recv()=>{
                last_seen.insert(id.clone(),Instant::now());let changed=online.insert(id.clone(),true)!=Some(true);
                if changed||addr.is_some(){let _=events.send(Event::Online{id,online:true,name,addr});}
            },
            _=tick.tick()=>{
                for friend in friends.read().await.iter().cloned(){
                    let id=friend.addr.id.to_string();
                    if last_seen.get(&id).is_some_and(|seen|seen.elapsed()>expiry)&&online.get(&id)==Some(&true){online.insert(id.clone(),false);let _=events.send(Event::Online{id:id.clone(),online:false,name:friend.name.clone(),addr:None});}
                    let endpoint=endpoint.clone();let tx=update.clone();tokio::spawn(async move{
                        if let Ok(reply)=exchange(&endpoint,&friend,Body::Ping).await{let _=tx.send(Update::Seen{id,name:reply.name,addr:Some(reply.addr)}).await;}
                    });
                }
            },
        }
    }
    endpoint.close().await;
    Ok(())
}
async fn exchange(endpoint: &Endpoint, friend: &Friend, body: Body) -> Result<Reply> {
    tokio::time::timeout(Duration::from_secs(3), async {
        let connection = endpoint.connect(friend.addr.clone(), ALPN).await?;
        let result = exchange_on(&connection, friend, body).await;
        connection.close(0u32.into(), b"done");
        result
    })
    .await?
}
async fn exchange_on(connection: &Connection, friend: &Friend, body: Body) -> Result<Reply> {
    let (mut send, mut recv) = connection.open_bi().await?;
    write(
        &mut send,
        &Request {
            token: friend.token.clone(),
            body,
        },
    )
    .await?;
    send.finish()?;
    let reply: Reply = read(&mut recv).await?;
    ensure!(
        reply.addr.id == friend.addr.id,
        "Идентичность друга не совпала"
    );
    Ok(reply)
}
async fn write<T: Serialize>(stream: &mut SendStream, value: &T) -> Result<()> {
    let bytes = serde_json::to_vec(value)?;
    ensure!(bytes.len() <= 16 * 1024, "Слишком большой пакет");
    stream.write_u32(bytes.len() as u32).await?;
    stream.write_all(&bytes).await?;
    Ok(())
}
async fn read<T: DeserializeOwned>(stream: &mut RecvStream) -> Result<T> {
    let len = stream.read_u32().await? as usize;
    ensure!(len <= 16 * 1024, "Слишком большой пакет");
    let mut bytes = vec![0; len];
    stream.read_exact(&mut bytes).await?;
    Ok(serde_json::from_slice(&bytes)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn ready(service: &Service) -> EndpointAddr {
        loop {
            if let Event::Ready(addr) = service
                .events
                .recv_timeout(Duration::from_secs(10))
                .unwrap()
            {
                return addr;
            }
        }
    }
    #[test]
    fn friends_presence_is_authenticated_and_survives_outside_rooms() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join(format!("contact-test-{}", crate::network::random_id()));
        let a_dir = root.join("a");
        let b_dir = root.join("b");
        std::fs::create_dir_all(&a_dir).unwrap();
        std::fs::create_dir_all(&b_dir).unwrap();
        let a = start(a_dir, "Alice".into(), vec![], true);
        let b = start(b_dir, "Bob".into(), vec![], true);
        let a_addr = ready(&a);
        let b_addr = ready(&b);
        let token = base64::Engine::encode(
            &base64::engine::general_purpose::URL_SAFE_NO_PAD,
            rand::random::<[u8; 32]>(),
        );
        a.commands
            .blocking_send(Command::Friends(vec![Friend {
                name: "Bob".into(),
                addr: b_addr.clone(),
                room_peer: "room-b".into(),
                token: token.clone(),
            }]))
            .unwrap();
        b.commands
            .blocking_send(Command::Friends(vec![Friend {
                name: "Alice".into(),
                addr: a_addr,
                room_peer: "room-a".into(),
                token,
            }]))
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(6);
        let mut connected = false;
        while Instant::now() < deadline {
            if let Ok(Event::Online { online: true, .. }) =
                a.events.recv_timeout(Duration::from_millis(200))
            {
                connected = true;
                break;
            }
        }
        assert!(connected);
        let invite = crate::network::Invite {
            version: 1,
            host: b_addr,
            secret: "x".repeat(43),
            name: "Test call".into(),
        };
        a.commands
            .blocking_send(Command::Call {
                friend: invite.host.id.to_string(),
                invite,
            })
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(6);
        let mut rang = false;
        while Instant::now() < deadline {
            if let Ok(Event::Call { name, .. }) = b.events.recv_timeout(Duration::from_millis(200))
            {
                assert_eq!(name, "Alice");
                rang = true;
                break;
            }
        }
        assert!(rang);
        drop(b);
        let deadline = Instant::now() + Duration::from_secs(6);
        let mut offline = false;
        while Instant::now() < deadline {
            if let Ok(Event::Online { online: false, .. }) =
                a.events.recv_timeout(Duration::from_millis(200))
            {
                offline = true;
                break;
            }
        }
        assert!(offline);
    }
}
