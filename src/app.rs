use crate::{
    network::{self, ChatMessage, Command, Event, Handle, Invite, Member, Presence},
    storage::DataPaths,
    ui_bits::{self as bits, ACCENT, BG, GREEN, Icon, MUTED, RED, SIDE, TEXT},
};
use chrono::TimeZone;
use eframe::egui::{self, Color32, RichText, Stroke, Vec2};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    fs::OpenOptions,
    io::Write,
    sync::{Arc, atomic::Ordering},
    time::{Duration, Instant},
};
#[derive(Clone, Serialize, Deserialize)]
struct SavedRoom {
    name: String,
    invite: String,
    id: String,
}
#[derive(Clone, Serialize, Deserialize)]
struct StreamVolume {
    muted: bool,
    volume: f32,
}
impl Default for StreamVolume {
    fn default() -> Self {
        Self {
            muted: false,
            volume: 1.0,
        }
    }
}
#[derive(Serialize, Deserialize)]
#[serde(default)]
struct Settings {
    name: String,
    input_device: String,
    output_device: String,
    push_to_talk: bool,
    last_invite: String,
    screen_fps: u32,
    screen_mbps: u32,
    share_audio: bool,
    rooms: Vec<SavedRoom>,
    only_streams: bool,
    show_members: bool,
    stream_volumes: HashMap<String, StreamVolume>,
    friends: Vec<crate::contacts::Friend>,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            name: String::new(),
            input_device: String::new(),
            output_device: String::new(),
            push_to_talk: false,
            last_invite: String::new(),
            screen_fps: 60,
            screen_mbps: 40,
            share_audio: true,
            rooms: vec![],
            only_streams: false,
            show_members: true,
            stream_volumes: HashMap::new(),
            friends: vec![],
        }
    }
}
enum Action {
    Create,
    Join,
    SelectRoom(usize),
    LeaveRoom,
    ToggleVoice,
    EndCall,
    ToggleMute,
    ToggleDeafen,
    ShowShare,
    StartShare,
    StopShare,
    Watch(String),
    StopWatch(String),
    StreamMute(String),
    StreamVolume(String),
    Focus(String),
    ToggleFull,
    Attach,
    Send,
    Reveal(std::path::PathBuf),
    SteamName,
    AddFriend(String),
    AcceptFriend,
    DeclineFriend,
    CallRoom,
    CallFriend(String),
    AcceptCall,
    DeclineCall,
}
struct IncomingCall {
    name: String,
    invite: Option<Invite>,
    friend: Option<String>,
    expires: Instant,
}
type SourceListResult = Result<Vec<(String, crate::screen::Source)>, String>;
#[derive(Clone)]
enum Tile {
    Stream(Member),
    Person(Member),
}
pub struct Campfire {
    paths: DataPaths,
    settings: Settings,
    handle: Option<Handle>,
    members: Vec<Member>,
    messages: Vec<ChatMessage>,
    seen: HashSet<String>,
    downloaded: HashMap<String, std::path::PathBuf>,
    own_id: String,
    room_id: Option<String>,
    room_name: String,
    pending_room_name: Option<String>,
    invite_output: String,
    invite_input: String,
    draft: String,
    status: String,
    search: String,
    audio: Option<crate::audio::Audio>,
    in_voice: bool,
    muted: bool,
    deafened: bool,
    last_presence: Presence,
    presence_tick: Instant,
    last_spoke: Instant,
    sharing: Option<crate::screen::Sharing>,
    desktop_audio: Option<crate::desktop_audio::Capture>,
    sources: Vec<(String, crate::screen::Source)>,
    selected_source: usize,
    source_loading: Option<std::sync::mpsc::Receiver<SourceListResult>>,
    players: HashMap<String, crate::video::Player>,
    frames: HashMap<String, Arc<crate::video::Decoded>>,
    renderers: HashMap<String, crate::video_gl::Renderer>,
    gl: Option<Arc<eframe::glow::Context>>,
    input_devices: crate::audio::DeviceList,
    output_devices: crate::audio::DeviceList,
    actions: Vec<Action>,
    room_dialog: bool,
    settings_dialog: bool,
    invite_dialog: bool,
    share_dialog: bool,
    create_name: String,
    fullscreen: bool,
    focus: Option<String>,
    voice_page: bool,
    brand: egui::TextureHandle,
    context: egui::Context,
    contacts: crate::contacts::Service,
    contact_addr: Option<iroh::EndpointAddr>,
    friend_online: HashMap<String, bool>,
    friend_request: Option<(String, crate::contacts::Friend)>,
    pending_friends: HashMap<String, String>,
    friends_page: bool,
    incoming_call: Option<IncomingCall>,
    ring_tick: Instant,
    pending_call: Option<String>,
    join_voice_when_ready: bool,
}
impl Campfire {
    pub fn new(cc: &eframe::CreationContext<'_>, paths: DataPaths) -> Self {
        cc.egui_ctx.set_visuals(egui::Visuals::dark());
        let mut style = (*cc.egui_ctx.style_of(egui::Theme::Dark)).clone();
        style.spacing.item_spacing = egui::vec2(8.0, 7.0);
        style.visuals.panel_fill = BG;
        style.visuals.window_fill = Color32::from_rgb(30, 31, 36);
        style.visuals.override_text_color = Some(TEXT);
        style.visuals.selection.bg_fill = Color32::from_rgb(87, 58, 47);
        style.visuals.widgets.inactive.bg_fill = Color32::from_rgb(39, 40, 46);
        style.visuals.widgets.hovered.bg_fill = Color32::from_rgb(54, 55, 63);
        cc.egui_ctx.set_style_of(egui::Theme::Dark, style);
        let mut settings: Settings = std::fs::read(paths.settings.join("settings.json"))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        if settings.name.trim().is_empty() {
            settings.name = crate::steam::nickname().unwrap_or_else(|| "Друг".into());
        }
        if ![30, 60].contains(&settings.screen_fps) {
            settings.screen_fps = 60;
        }
        settings.screen_mbps = settings.screen_mbps.clamp(5, 100);
        if settings.rooms.is_empty()
            && let Ok(invite) = Invite::parse(&settings.last_invite)
        {
            settings.rooms.push(SavedRoom {
                name: invite.name.clone(),
                id: invite.room_id(),
                invite: settings.last_invite.clone(),
            });
        }
        let (input_devices, output_devices) = crate::audio::devices();
        let contacts = crate::contacts::start(
            paths.settings.clone(),
            settings.name.clone(),
            settings.friends.clone(),
            false,
        );
        cc.egui_ctx
            .send_viewport_cmd(egui::ViewportCommand::Title(format!(
                "{} — Campfire",
                settings.name
            )));
        let brand = cc.egui_ctx.load_texture(
            "Campfire",
            egui::ColorImage::from_rgba_unmultiplied(
                [64, 64],
                include_bytes!("../assets/Campfire.rgba"),
            ),
            egui::TextureOptions::LINEAR,
        );
        Self {
            paths,
            settings,
            handle: None,
            members: vec![],
            messages: vec![],
            seen: HashSet::new(),
            downloaded: HashMap::new(),
            own_id: String::new(),
            room_id: None,
            room_name: String::new(),
            pending_room_name: None,
            invite_output: String::new(),
            invite_input: String::new(),
            draft: String::new(),
            status: String::new(),
            search: String::new(),
            audio: None,
            in_voice: false,
            muted: false,
            deafened: false,
            last_presence: Presence::default(),
            presence_tick: Instant::now(),
            last_spoke: Instant::now() - Duration::from_secs(1),
            sharing: None,
            desktop_audio: None,
            sources: vec![],
            selected_source: 0,
            source_loading: None,
            players: HashMap::new(),
            frames: HashMap::new(),
            renderers: HashMap::new(),
            gl: cc.gl.clone(),
            input_devices,
            output_devices,
            actions: vec![],
            room_dialog: false,
            settings_dialog: false,
            invite_dialog: false,
            share_dialog: false,
            create_name: "Своя компания".into(),
            fullscreen: false,
            focus: None,
            voice_page: false,
            brand,
            context: cc.egui_ctx.clone(),
            contacts,
            contact_addr: None,
            friend_online: HashMap::new(),
            friend_request: None,
            pending_friends: HashMap::new(),
            friends_page: false,
            incoming_call: None,
            ring_tick: Instant::now() - Duration::from_secs(5),
            pending_call: None,
            join_voice_when_ready: false,
        }
    }
    fn save_settings(&mut self) {
        self.context
            .send_viewport_cmd(egui::ViewportCommand::Title(format!(
                "{} — Campfire",
                self.settings.name
            )));
        let _ = self
            .contacts
            .commands
            .try_send(crate::contacts::Command::Name(self.settings.name.clone()));
        if let Err(e) =
            crate::storage::save_json(&self.paths.settings.join("settings.json"), &self.settings)
        {
            eprintln!("settings: {e:#}");
            self.status = "Не удалось сохранить настройки".into();
        }
    }
    fn connect(&mut self, invite: Option<Invite>, name: Option<String>) {
        self.leave_room();
        self.pending_room_name = name;
        self.messages.clear();
        self.seen.clear();
        self.downloaded.clear();
        self.save_settings();
        self.handle = Some(network::start(
            self.paths.settings.clone(),
            self.settings.name.trim().to_owned(),
            invite,
            false,
        ));
        self.status = "Подключение к комнате…".into();
        self.room_dialog = false;
        self.friends_page = false;
    }
    fn audio_output(&mut self) -> anyhow::Result<()> {
        if self.audio.is_none() {
            self.audio = Some(crate::audio::Audio::open(&self.settings.output_device)?);
        }
        Ok(())
    }
    fn voice(&mut self) -> anyhow::Result<()> {
        if self.in_voice {
            self.end_call();
            return Ok(());
        }
        self.audio_output()?;
        let sender = self
            .handle
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("Сначала войди в комнату"))?
            .audio
            .clone();
        self.audio
            .as_mut()
            .unwrap()
            .microphone(sender, &self.settings.input_device, true)?;
        self.in_voice = true;
        self.voice_page = true;
        self.friends_page = false;
        Ok(())
    }
    fn stop_share(&mut self) {
        self.sharing.take();
        self.desktop_audio.take();
        let own = self.own_id.clone();
        self.remove_view(&own);
    }
    fn end_call(&mut self) {
        self.stop_share();
        self.in_voice = false;
        if let (Some(audio), Some(handle)) = (&mut self.audio, &self.handle) {
            let _ = audio.microphone(handle.audio.clone(), &self.settings.input_device, false);
        }
        let ids = self.players.keys().cloned().collect::<Vec<_>>();
        for id in ids {
            self.remove_view(&id);
        }
        self.audio.take();
        self.focus = None;
        self.voice_page = false;
    }
    fn leave_room(&mut self) {
        self.end_call();
        self.handle.take();
        self.members.clear();
        self.room_id = None;
        self.room_name.clear();
        self.invite_output.clear();
        self.last_presence = Presence::default();
    }
    fn remove_view(&mut self, id: &str) {
        self.players.remove(id);
        self.frames.remove(id);
        if let Some(mut renderer) = self.renderers.remove(id)
            && let Some(gl) = &self.gl
        {
            renderer.destroy(gl);
        }
        if let Some(handle) = &self.handle {
            let _ = handle.commands.try_send(Command::Watch {
                peer: id.to_owned(),
                enabled: false,
            });
        }
        if let Some(audio) = &self.audio {
            audio.stream_volume(id, 0.0);
        }
        if self.focus.as_deref() == Some(id) {
            self.focus = None;
        }
    }
    fn watch(&mut self, id: String) -> anyhow::Result<()> {
        self.audio_output()?;
        self.players
            .entry(id.clone())
            .or_insert_with(crate::video::Player::new);
        self.renderers.entry(id.clone()).or_default();
        if let Some(handle) = &self.handle {
            handle.commands.try_send(Command::Watch {
                peer: id.clone(),
                enabled: true,
            })?;
        }
        self.volume(&id);
        Ok(())
    }
    fn volume(&self, id: &str) {
        if let Some(audio) = &self.audio {
            let config = self
                .settings
                .stream_volumes
                .get(id)
                .cloned()
                .unwrap_or_default();
            audio.stream_volume(id, if config.muted { 0.0 } else { config.volume });
        }
    }
    fn start_share(&mut self) -> anyhow::Result<()> {
        let source = self
            .sources
            .get(self.selected_source)
            .ok_or_else(|| anyhow::anyhow!("Выбери экран или окно"))?
            .1
            .clone();
        let handle = self
            .handle
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("Сначала войди в комнату"))?;
        self.sharing = Some(crate::screen::Sharing::start(
            source.clone(),
            handle.screen.clone(),
            self.settings.screen_fps,
            self.settings.screen_mbps,
        ));
        if self.settings.share_audio {
            self.desktop_audio = Some(crate::desktop_audio::Capture::start(
                source,
                handle.system_audio.clone(),
            ));
        }
        self.players
            .insert(self.own_id.clone(), crate::video::Player::new());
        self.renderers.entry(self.own_id.clone()).or_default();
        self.voice_page = true;
        self.share_dialog = false;
        self.save_settings();
        Ok(())
    }
    fn send_message(&mut self) {
        if self.draft.trim().is_empty() {
            return;
        }
        if let Some(handle) = &self.handle {
            match handle
                .commands
                .try_send(Command::Text(self.draft.trim_end().to_owned()))
            {
                Ok(()) => self.draft.clear(),
                Err(_) => self.status = "Сообщение не отправлено. Проверь соединение".into(),
            }
        }
    }
    fn own_contact(&self, token: String) -> anyhow::Result<crate::contacts::Friend> {
        Ok(crate::contacts::Friend {
            name: self.settings.name.clone(),
            addr: self
                .contact_addr
                .clone()
                .ok_or_else(|| anyhow::anyhow!("Список друзей ещё подключается"))?,
            room_peer: self.own_id.clone(),
            token,
        })
    }
    fn store_friend(&mut self, friend: crate::contacts::Friend) {
        if let Some(saved) = self
            .settings
            .friends
            .iter_mut()
            .find(|f| f.addr.id == friend.addr.id)
        {
            *saved = friend;
        } else {
            self.settings.friends.push(friend);
        }
        self.save_settings();
        let _ = self
            .contacts
            .commands
            .try_send(crate::contacts::Command::Friends(
                self.settings.friends.clone(),
            ));
    }
    fn answer_call(&mut self, accepted: bool) -> anyhow::Result<()> {
        let Some(call) = self.incoming_call.take() else {
            return Ok(());
        };
        if let Some(audio) = &self.audio {
            audio.remove_peer("__ring");
        }
        if let Some(friend) = call.friend {
            let _ = self
                .contacts
                .commands
                .try_send(crate::contacts::Command::Answer { friend, accepted });
        }
        if accepted {
            if let Some(invite) = call.invite
                && self.room_id.as_ref() != Some(&invite.room_id())
            {
                self.connect(Some(invite), None);
                self.join_voice_when_ready = true;
            } else if !self.in_voice {
                self.voice()?;
            }
        }
        Ok(())
    }
    fn poll_contacts(&mut self) {
        while let Ok(event) = self.contacts.events.try_recv() {
            match event {
                crate::contacts::Event::Ready(addr) => {
                    self.contact_addr = Some(addr.clone());
                    if let Some(handle) = &self.handle {
                        let _ = handle.commands.try_send(Command::Contact(addr));
                    }
                }
                crate::contacts::Event::Online {
                    id,
                    online,
                    name,
                    addr,
                } => {
                    self.friend_online.insert(id.clone(), online);
                    let mut changed = false;
                    if let Some(friend) = self
                        .settings
                        .friends
                        .iter_mut()
                        .find(|f| f.addr.id.to_string() == id)
                    {
                        let name = name.chars().take(40).collect::<String>();
                        if friend.name != name {
                            friend.name = name;
                            changed = true;
                        }
                        if let Some(addr) = addr
                            && friend.addr != addr
                        {
                            friend.addr = addr;
                            changed = true;
                        }
                    }
                    if changed {
                        self.save_settings();
                        let _ = self
                            .contacts
                            .commands
                            .try_send(crate::contacts::Command::Friends(
                                self.settings.friends.clone(),
                            ));
                    }
                }
                crate::contacts::Event::Call { id, name, invite } => {
                    if self.in_voice && self.room_id.as_ref() == Some(&invite.room_id()) {
                        let _ = self
                            .contacts
                            .commands
                            .try_send(crate::contacts::Command::Answer {
                                friend: id,
                                accepted: true,
                            });
                    } else {
                        self.incoming_call = Some(IncomingCall {
                            name,
                            invite: Some(invite),
                            friend: Some(id),
                            expires: Instant::now() + Duration::from_secs(30),
                        });
                        self.ring_tick = Instant::now() - Duration::from_secs(5);
                    }
                }
                crate::contacts::Event::Answer { id, accepted } => {
                    let name = self
                        .settings
                        .friends
                        .iter()
                        .find(|f| f.addr.id.to_string() == id)
                        .map(|f| f.name.as_str())
                        .unwrap_or("Друг");
                    self.status = format!(
                        "{name} {} вызов",
                        if accepted {
                            "принял"
                        } else {
                            "отклонил"
                        }
                    );
                }
                crate::contacts::Event::Status(status) => self.status = status,
            }
        }
        if self
            .incoming_call
            .as_ref()
            .is_some_and(|call| Instant::now() >= call.expires)
        {
            let _ = self.answer_call(false);
        }
        if self.incoming_call.is_some() && self.ring_tick.elapsed() > Duration::from_secs(3) {
            if self.audio_output().is_ok()
                && let Some(audio) = &self.audio
            {
                audio.ringtone();
            }
            self.ring_tick = Instant::now();
        }
    }
    fn poll(&mut self) {
        self.poll_contacts();
        if let Some(receiver) = &self.source_loading
            && let Ok(result) = receiver.try_recv()
        {
            self.source_loading = None;
            match result {
                Ok(sources) => self.sources = sources,
                Err(error) => self.status = error,
            }
        }
        if let Some(audio) = &self.audio {
            audio.muted.store(
                self.muted || (self.settings.push_to_talk && !crate::audio::ptt_pressed()),
                Ordering::Relaxed,
            );
            audio.deafened.store(self.deafened, Ordering::Relaxed);
            if f32::from_bits(audio.level.load(Ordering::Relaxed)) > 0.025 {
                self.last_spoke = Instant::now();
            }
            while let Ok(error) = audio.errors.try_recv() {
                self.status = error;
            }
        }
        if let Some(handle) = &self.handle {
            while let Ok((id, packet)) = handle.audio_events.try_recv() {
                if self.in_voice
                    && let Some(audio) = &self.audio
                {
                    audio.receive(id, &packet);
                }
            }
            while let Ok((id, packet)) = handle.system_audio_events.try_recv() {
                if self.players.contains_key(&id)
                    && id != self.own_id
                    && let Some(audio) = &self.audio
                {
                    audio.receive_system(&id, &packet);
                }
            }
            while let Ok((id, packet)) = handle.screen_events.try_recv() {
                if let Some(player) = self.players.get(&id) {
                    player.submit(packet);
                }
            }
        }
        for (id, player) in &self.players {
            if let Some(frame) = player.take_latest() {
                self.frames.insert(id.clone(), frame);
            }
            while let Ok(error) = player.errors.try_recv() {
                self.status = error;
            }
        }
        if let Some(sharing) = &self.sharing
            && let Ok(error) = sharing.errors.try_recv()
        {
            self.status = error;
            self.stop_share();
        }
        if let Some(capture) = &self.desktop_audio
            && let Ok(error) = capture.errors.try_recv()
        {
            self.status = error;
            self.desktop_audio.take();
        }
        while let Some(event) = self.handle.as_ref().and_then(|h| h.events.try_recv().ok()) {
            match event {
                Event::Ready { mut invite, own_id } => {
                    self.own_id = own_id;
                    if let Some(addr) = &self.contact_addr
                        && let Some(handle) = &self.handle
                    {
                        let _ = handle.commands.try_send(Command::Contact(addr.clone()));
                    }
                    if let Some(name) = self.pending_room_name.take() {
                        invite.name = name;
                    }
                    self.room_name = invite.name.clone();
                    self.room_id = Some(invite.room_id());
                    self.invite_output = invite.encode().unwrap_or_default();
                    self.settings.last_invite = self.invite_output.clone();
                    let room = SavedRoom {
                        name: self.room_name.clone(),
                        invite: self.invite_output.clone(),
                        id: invite.room_id(),
                    };
                    if let Some(saved) = self.settings.rooms.iter_mut().find(|r| r.id == room.id) {
                        *saved = room;
                    } else {
                        self.settings.rooms.push(room);
                    }
                    self.save_settings();
                    self.status.clear();
                    if self.join_voice_when_ready {
                        self.join_voice_when_ready = false;
                        if let Err(error) = self.voice() {
                            self.status = error.to_string();
                        }
                    }
                    if let Some(friend) = self.pending_call.take() {
                        let _ = self
                            .contacts
                            .commands
                            .try_send(crate::contacts::Command::Call {
                                friend,
                                invite: invite.clone(),
                            });
                    }
                    if let Some(id) = &self.room_id {
                        match std::fs::read_to_string(self.paths.chats.join(format!("{id}.jsonl")))
                        {
                            Ok(text) => {
                                for line in text.lines() {
                                    if let Ok(message) = serde_json::from_str::<ChatMessage>(line)
                                        && self.seen.insert(message.id.clone())
                                    {
                                        self.messages.push(message);
                                    }
                                }
                            }
                            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                            Err(_) => self.status = "Не удалось прочитать историю сообщений".into(),
                        }
                    }
                }
                Event::Members(members) => {
                    let removed = self
                        .members
                        .iter()
                        .filter(|old| !members.iter().any(|m| m.addr.id == old.addr.id))
                        .map(|m| m.addr.id.to_string())
                        .collect::<Vec<_>>();
                    for id in removed {
                        self.remove_view(&id);
                        if let Some(audio) = &self.audio {
                            audio.remove_peer(&id);
                        }
                    }
                    let ended = members
                        .iter()
                        .filter(|m| m.addr.id.to_string() != self.own_id && !m.presence.sharing)
                        .map(|m| m.addr.id.to_string())
                        .filter(|id| self.players.contains_key(id))
                        .collect::<Vec<_>>();
                    for id in ended {
                        self.remove_view(&id);
                    }
                    self.members = members;
                }
                Event::Message(message) => {
                    if !self.seen.insert(message.id.clone()) {
                        continue;
                    }
                    if message.author == self.own_id
                        && message.attachment.is_some()
                        && self.status == "Подготовка файла…"
                    {
                        self.status.clear();
                    }
                    if let Some(room) = &self.room_id {
                        let result = (|| -> anyhow::Result<()> {
                            let mut file = OpenOptions::new()
                                .create(true)
                                .append(true)
                                .open(self.paths.chats.join(format!("{room}.jsonl")))?;
                            serde_json::to_writer(&mut file, &message)?;
                            file.write_all(b"\n")?;
                            Ok(())
                        })();
                        if let Err(error) = result {
                            eprintln!("history: {error:#}");
                            self.status = "Не удалось сохранить сообщение".into();
                        }
                    }
                    self.messages.push(message);
                }
                Event::Status(status) => self.status = status,
                Event::FileSaved { id, path } => {
                    self.downloaded.insert(id, path);
                    self.status = "Файл скачан".into();
                }
                Event::FriendRequest { peer, profile } => {
                    if !self
                        .settings
                        .friends
                        .iter()
                        .any(|f| f.addr.id == profile.addr.id)
                    {
                        self.friend_request = Some((peer, profile));
                    }
                }
                Event::FriendAccepted { peer, profile } => {
                    if self.pending_friends.get(&peer) == Some(&profile.token) {
                        self.pending_friends.remove(&peer);
                        self.store_friend(profile);
                        self.status = "Друг добавлен".into();
                    }
                }
                Event::Ring { peer, name } => {
                    if !self.in_voice {
                        let friend = self
                            .settings
                            .friends
                            .iter()
                            .find(|f| f.room_peer == peer)
                            .map(|f| f.addr.id.to_string());
                        self.incoming_call = Some(IncomingCall {
                            name,
                            invite: None,
                            friend,
                            expires: Instant::now() + Duration::from_secs(30),
                        });
                        self.ring_tick = Instant::now() - Duration::from_secs(5);
                    }
                }
                Event::FriendDeclined { peer } => {
                    self.pending_friends.remove(&peer);
                    self.status = "Запрос в друзья отклонён".into();
                }
            }
        }
        if self.presence_tick.elapsed() >= Duration::from_millis(100) {
            let presence = Presence {
                voice: self.in_voice,
                muted: self.muted,
                deafened: self.deafened,
                sharing: self.sharing.is_some(),
                speaking: self.in_voice
                    && !self.muted
                    && !self.deafened
                    && self.last_spoke.elapsed() < Duration::from_millis(180),
                system_audio: self.desktop_audio.is_some(),
            };
            if presence != self.last_presence
                && let Some(handle) = &self.handle
                && handle
                    .commands
                    .try_send(Command::Presence(presence.clone()))
                    .is_ok()
            {
                self.last_presence = presence;
            }
            self.presence_tick = Instant::now();
        }
    }
    fn apply(&mut self, ctx: &egui::Context) {
        for action in std::mem::take(&mut self.actions) {
            let result = (|| -> anyhow::Result<()> {
                match action {
                    Action::Create => {
                        let name = self.create_name.trim().chars().take(60).collect::<String>();
                        anyhow::ensure!(!name.is_empty(), "Введи название комнаты");
                        self.connect(None, Some(name));
                    }
                    Action::Join => {
                        let invite = Invite::parse(&self.invite_input)?;
                        self.connect(Some(invite), None);
                    }
                    Action::SelectRoom(index) => {
                        if let Some(room) = self.settings.rooms.get(index) {
                            let invite = Invite::parse(&room.invite)?;
                            self.connect(Some(invite), None);
                        }
                    }
                    Action::LeaveRoom => self.leave_room(),
                    Action::ToggleVoice => self.voice()?,
                    Action::EndCall => self.end_call(),
                    Action::ToggleMute => self.muted = !self.muted,
                    Action::ToggleDeafen => self.deafened = !self.deafened,
                    Action::ShowShare => {
                        let (tx, rx) = std::sync::mpsc::channel();
                        self.source_loading = Some(rx);
                        self.sources.clear();
                        std::thread::spawn(move || {
                            let _ = tx.send(crate::screen::sources().map_err(|error| {
                                format!("Не удалось получить список экранов и окон: {error}")
                            }));
                        });
                        self.selected_source = 0;
                        self.share_dialog = true;
                    }
                    Action::StartShare => self.start_share()?,
                    Action::StopShare => self.stop_share(),
                    Action::Watch(id) => self.watch(id)?,
                    Action::StopWatch(id) => self.remove_view(&id),
                    Action::StreamMute(id) => {
                        let state = self.settings.stream_volumes.entry(id.clone()).or_default();
                        state.muted = !state.muted;
                        self.volume(&id);
                    }
                    Action::StreamVolume(id) => self.volume(&id),
                    Action::Focus(id) => {
                        if self.focus.as_deref() == Some(&id) {
                            self.focus = None;
                        } else {
                            self.focus = Some(id);
                        }
                    }
                    Action::ToggleFull => {
                        self.fullscreen = !self.fullscreen;
                        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(self.fullscreen));
                    }
                    Action::Attach => {
                        if let Some(path) = rfd::FileDialog::new()
                            .set_title("Отправить файл в комнату")
                            .pick_file()
                            && let Some(handle) = &self.handle
                        {
                            handle.commands.try_send(Command::Offer(path))?;
                            self.status = "Подготовка файла…".into();
                        }
                    }
                    Action::Send => self.send_message(),
                    Action::Reveal(path) => {
                        if let Some(parent) = path.parent() {
                            std::process::Command::new("explorer.exe")
                                .arg(parent)
                                .spawn()?;
                        }
                    }
                    Action::SteamName => {
                        self.settings.name = crate::steam::nickname().ok_or_else(|| {
                            anyhow::anyhow!("Не удалось найти ник Steam на этом компьютере")
                        })?;
                        self.save_settings();
                    }
                    Action::AddFriend(peer) => {
                        use base64::Engine;
                        let token = base64::engine::general_purpose::URL_SAFE_NO_PAD
                            .encode(rand::random::<[u8; 32]>());
                        let profile = self.own_contact(token.clone())?;
                        if let Some(handle) = &self.handle {
                            handle.commands.try_send(Command::FriendRequest {
                                peer: peer.clone(),
                                profile,
                            })?;
                            self.pending_friends.insert(peer, token);
                            self.status = "Запрос в друзья отправлен".into();
                        }
                    }
                    Action::AcceptFriend => {
                        if let Some((peer, profile)) = self.friend_request.take() {
                            let own = self.own_contact(profile.token.clone())?;
                            if let Some(handle) = &self.handle {
                                handle
                                    .commands
                                    .try_send(Command::FriendAccepted { peer, profile: own })?;
                            }
                            self.store_friend(profile);
                        }
                    }
                    Action::DeclineFriend => {
                        if let Some((peer, _)) = self.friend_request.take()
                            && let Some(handle) = &self.handle
                        {
                            let _ = handle.commands.try_send(Command::FriendDeclined { peer });
                        }
                    }
                    Action::CallRoom => {
                        if !self.in_voice {
                            self.voice()?;
                        }
                        if let Some(handle) = &self.handle {
                            handle.commands.try_send(Command::Ring)?;
                            self.status = "Звоним участникам комнаты…".into();
                        }
                    }
                    Action::CallFriend(id) => {
                        anyhow::ensure!(
                            self.friend_online.get(&id) == Some(&true),
                            "Друг сейчас не в сети"
                        );
                        if self.room_id.is_none() {
                            let name = self
                                .settings
                                .friends
                                .iter()
                                .find(|f| f.addr.id.to_string() == id)
                                .map(|f| format!("Звонок с {}", f.name))
                                .unwrap_or_else(network::default_room_name);
                            self.connect(None, Some(name));
                            self.pending_call = Some(id);
                            self.join_voice_when_ready = true;
                        } else {
                            if !self.in_voice {
                                self.voice()?;
                            }
                            let invite = Invite::parse(&self.invite_output)?;
                            self.contacts
                                .commands
                                .try_send(crate::contacts::Command::Call { friend: id, invite })?;
                            self.status = "Звоним другу…".into();
                        }
                    }
                    Action::AcceptCall => self.answer_call(true)?,
                    Action::DeclineCall => self.answer_call(false)?,
                }
                Ok(())
            })();
            if let Err(error) = result {
                self.status = error.to_string();
            }
        }
    }
    fn rail(&mut self, ui: &mut egui::Ui) {
        egui::Panel::left("rail")
            .exact_size(64.0)
            .frame(
                egui::Frame::new()
                    .fill(Color32::from_rgb(13, 13, 15))
                    .inner_margin(8),
            )
            .show(ui, |ui| {
                ui.add_space(4.0);
                if ui
                    .add(
                        egui::Button::image(
                            egui::Image::new(&self.brand).fit_to_exact_size(Vec2::splat(46.0)),
                        )
                        .frame(false),
                    )
                    .on_hover_text("Campfire")
                    .clicked()
                {
                    self.voice_page = false;
                    self.friends_page = true;
                }
                ui.add_space(8.0);
                ui.separator();
                let rooms = self.settings.rooms.clone();
                for (index, room) in rooms.iter().enumerate() {
                    let active = self.room_id.as_ref() == Some(&room.id);
                    let (rect, response) =
                        ui.allocate_exact_size(Vec2::splat(46.0), egui::Sense::click());
                    ui.painter().rect_filled(
                        rect,
                        if active { 14.0 } else { 23.0 },
                        if active {
                            ACCENT
                        } else {
                            Color32::from_rgb(42, 43, 49)
                        },
                    );
                    ui.painter().text(
                        rect.center(),
                        egui::Align2::CENTER_CENTER,
                        room.name
                            .chars()
                            .next()
                            .unwrap_or('К')
                            .to_uppercase()
                            .to_string(),
                        egui::FontId::proportional(19.0),
                        if active { SIDE } else { TEXT },
                    );
                    if response.on_hover_text(&room.name).clicked() && !active {
                        self.actions.push(Action::SelectRoom(index));
                    }
                }
                ui.add_space(8.0);
                if bits::icon_button(ui, Icon::Plus, false, "Создать комнату или присоединиться")
                    .clicked()
                {
                    self.room_dialog = true;
                }
            });
    }
    fn channels(&mut self, ui: &mut egui::Ui) {
        egui::Panel::left("channels")
            .exact_size(250.0)
            .frame(egui::Frame::new().fill(SIDE).inner_margin(10))
            .show(ui, |ui| {
                ui.add_space(4.0);
                ui.label(
                    RichText::new(if self.room_name.is_empty() {
                        "Campfire"
                    } else {
                        &self.room_name
                    })
                    .strong()
                    .size(17.0),
                );
                ui.add_space(8.0);
                ui.separator();
                egui::Panel::bottom("profile")
                    .frame(
                        egui::Frame::new()
                            .fill(Color32::from_rgb(24, 25, 29))
                            .inner_margin(7),
                    )
                    .show(ui, |ui| {
                        if self.in_voice || self.sharing.is_some() || !self.players.is_empty() {
                            ui.colored_label(
                                GREEN,
                                if self.in_voice {
                                    "Голосовая связь подключена"
                                } else {
                                    "Просмотр трансляций"
                                },
                            );
                            ui.small(&self.room_name);
                            ui.horizontal(|ui| {
                                if bits::icon_button(
                                    ui,
                                    Icon::Share,
                                    self.sharing.is_some(),
                                    "Демонстрация экрана",
                                )
                                .clicked()
                                {
                                    self.actions.push(if self.sharing.is_some() {
                                        Action::StopShare
                                    } else {
                                        Action::ShowShare
                                    });
                                }
                                if bits::icon_button(ui, Icon::Hangup, true, "Выйти из звонка")
                                    .clicked()
                                {
                                    self.actions.push(Action::EndCall);
                                }
                            });
                            ui.separator();
                        }
                        ui.horizontal(|ui| {
                            bits::avatar(
                                ui,
                                &self.settings.name,
                                &self.own_id,
                                30.0,
                                self.last_presence.speaking,
                            );
                            ui.vertical(|ui| {
                                ui.label(RichText::new(&self.settings.name).strong());
                                ui.label(
                                    RichText::new(if self.in_voice {
                                        "В голосовой комнате"
                                    } else if self.handle.is_some() {
                                        "В сети"
                                    } else {
                                        "Не в комнате"
                                    })
                                    .size(10.0)
                                    .color(MUTED),
                                );
                            });
                        });
                        ui.horizontal(|ui| {
                            if bits::icon_button(ui, Icon::Mic, self.muted, "Микрофон").clicked()
                            {
                                self.actions.push(Action::ToggleMute);
                            }
                            if bits::icon_button(ui, Icon::Sound, self.deafened, "Звук").clicked()
                            {
                                self.actions.push(Action::ToggleDeafen);
                            }
                            if bits::icon_button(ui, Icon::Settings, false, "Настройки").clicked()
                            {
                                self.settings_dialog = true;
                            }
                        });
                    });
                egui::ScrollArea::vertical().show(ui, |ui| {
                    if ui.selectable_label(self.friends_page, "Друзья").clicked() {
                        self.friends_page = true;
                    }
                    ui.add(
                        egui::TextEdit::singleline(&mut self.search)
                            .hint_text("Найти комнату")
                            .desired_width(f32::INFINITY),
                    );
                    ui.add_space(12.0);
                    if self.handle.is_some() {
                        ui.label(RichText::new("ТЕКСТОВЫЕ КАНАЛЫ").size(10.0).color(MUTED));
                        if ui.selectable_label(!self.voice_page, "#   общий").clicked() {
                            self.voice_page = false;
                            self.friends_page = false;
                        }
                        ui.add_space(16.0);
                        ui.label(RichText::new("ГОЛОСОВЫЕ КАНАЛЫ").size(10.0).color(MUTED));
                        ui.horizontal(|ui| {
                            bits::paint_icon(
                                ui.painter(),
                                ui.cursor().min + egui::vec2(10.0, 11.0),
                                Icon::Sound,
                                MUTED,
                            );
                            ui.add_space(23.0);
                            if ui.selectable_label(self.voice_page, "Голосовая").clicked()
                            {
                                self.voice_page = true;
                                self.friends_page = false;
                                if !self.in_voice {
                                    self.actions.push(Action::ToggleVoice);
                                }
                            }
                        });
                        for member in self.members.iter().filter(|m| m.presence.voice) {
                            ui.horizontal(|ui| {
                                ui.add_space(20.0);
                                bits::avatar(
                                    ui,
                                    &member.name,
                                    &member.addr.id.to_string(),
                                    22.0,
                                    member.presence.speaking,
                                );
                                ui.label(
                                    RichText::new(&member.name).color(if member.presence.muted {
                                        MUTED
                                    } else {
                                        TEXT
                                    }),
                                );
                            });
                        }
                        ui.add_space(16.0);
                        if ui.button("Пригласить друзей").clicked() {
                            self.invite_dialog = true;
                        }
                        if ui.small_button("Выйти из комнаты").clicked() {
                            self.actions.push(Action::LeaveRoom);
                        }
                        ui.add_space(22.0);
                    }
                    ui.label(RichText::new("КОМНАТЫ").size(10.0).color(MUTED));
                    for (index, room) in self.settings.rooms.iter().enumerate() {
                        if !self.search.is_empty()
                            && !room
                                .name
                                .to_lowercase()
                                .contains(&self.search.to_lowercase())
                        {
                            continue;
                        }
                        if ui
                            .selectable_label(self.room_id.as_ref() == Some(&room.id), &room.name)
                            .clicked()
                        {
                            self.actions.push(Action::SelectRoom(index));
                        }
                    }
                    if ui.button("+  Добавить комнату").clicked() {
                        self.room_dialog = true;
                    }
                });
            });
    }
    fn member_list(&mut self, ui: &mut egui::Ui) {
        egui::Panel::right("members")
            .exact_size(205.0)
            .frame(egui::Frame::new().fill(SIDE).inner_margin(12))
            .show(ui, |ui| {
                ui.add_space(15.0);
                ui.label(
                    RichText::new(format!("УЧАСТНИКИ — {}", self.members.len()))
                        .size(11.0)
                        .color(MUTED),
                );
                ui.add_space(12.0);
                egui::ScrollArea::vertical().show(ui, |ui| {
                    for member in &self.members {
                        let id = member.addr.id.to_string();
                        ui.horizontal(|ui| {
                            bits::avatar(ui, &member.name, &id, 32.0, member.presence.speaking);
                            ui.vertical(|ui| {
                                ui.label(&member.name);
                                let status = if member.presence.sharing {
                                    "Демонстрирует экран"
                                } else if member.presence.muted {
                                    "Микрофон выключен"
                                } else if member.presence.voice {
                                    "В голосовой комнате"
                                } else {
                                    "В сети"
                                };
                                ui.label(RichText::new(status).size(10.0).color(
                                    if member.presence.sharing {
                                        GREEN
                                    } else {
                                        MUTED
                                    },
                                ));
                                if id != self.own_id {
                                    if self.settings.friends.iter().any(|f| f.room_peer == id) {
                                        ui.label(RichText::new("Друг").size(10.0).color(GREEN));
                                    } else if self.pending_friends.contains_key(&id) {
                                        ui.small("Запрос отправлен");
                                    } else if ui
                                        .add_enabled(
                                            member.contact.is_some() && self.contact_addr.is_some(),
                                            egui::Button::new("В друзья").small(),
                                        )
                                        .clicked()
                                    {
                                        self.actions.push(Action::AddFriend(id.clone()));
                                    }
                                }
                            });
                        });
                        ui.add_space(9.0);
                    }
                });
            });
    }
    fn call_controls(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.add_space(((ui.available_width() - 400.0) * 0.5).max(0.0));
            if bits::icon_button(ui, Icon::Mic, self.muted, "Включить / выключить микрофон")
                .clicked()
            {
                self.actions.push(Action::ToggleMute);
            }
            if bits::icon_button(
                ui,
                Icon::Sound,
                self.deafened,
                "Включить / выключить весь звук",
            )
            .clicked()
            {
                self.actions.push(Action::ToggleDeafen);
            }
            if bits::icon_button(
                ui,
                Icon::Share,
                self.sharing.is_some(),
                "Демонстрация экрана",
            )
            .clicked()
            {
                self.actions.push(if self.sharing.is_some() {
                    Action::StopShare
                } else {
                    Action::ShowShare
                });
            }
            if bits::icon_button(ui, Icon::Hangup, true, "Отключиться от звонка").clicked()
            {
                self.actions.push(Action::EndCall);
            }
            ui.separator();
            ui.checkbox(&mut self.settings.only_streams, "Только трансляции");
            if bits::icon_button(
                ui,
                Icon::Full,
                false,
                if self.fullscreen {
                    "Выйти из полноэкранного режима"
                } else {
                    "На весь экран"
                },
            )
            .clicked()
            {
                self.actions.push(Action::ToggleFull);
            }
            if self.focus.is_some() && ui.button("Показать все").clicked() {
                self.focus = None;
            }
        });
    }
    fn stage(&mut self, ui: &mut egui::Ui, size: Vec2) {
        let members = self.members.clone();
        let mut tiles = vec![];
        for member in &members {
            if member.presence.sharing
                || member.addr.id.to_string() == self.own_id && self.sharing.is_some()
            {
                tiles.push(Tile::Stream(member.clone()));
            }
        }
        if !self.settings.only_streams {
            for member in &members {
                if member.presence.voice {
                    tiles.push(Tile::Person(member.clone()));
                }
            }
        }
        if let Some(focus) = &self.focus {
            tiles.retain(
                |tile| matches!(tile,Tile::Stream(member)if member.addr.id.to_string()==*focus),
            );
        }
        let count = tiles.len();
        let size = egui::vec2(size.x.max(1.0), size.y.max(1.0));
        let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
        ui.painter()
            .rect_filled(rect, 0.0, Color32::from_rgb(5, 5, 7));
        if tiles.is_empty() {
            ui.scope_builder(
                egui::UiBuilder::new()
                    .max_rect(rect.shrink(20.0))
                    .layout(egui::Layout::top_down(egui::Align::Center)),
                |ui| {
                    ui.add_space((size.y * 0.27).max(8.0));
                    ui.label(
                        RichText::new(if self.settings.only_streams {
                            "Сейчас нет трансляций"
                        } else {
                            "Голосовая комната"
                        })
                        .size(21.0),
                    );
                    if !self.in_voice
                        && self.handle.is_some()
                        && ui.button("Подключиться к голосовой").clicked()
                    {
                        self.actions.push(Action::ToggleVoice);
                    }
                    ui.label(
                        RichText::new("Можно общаться, играть и показывать экран друзьям")
                            .color(MUTED),
                    );
                },
            );
            ui.advance_cursor_after_rect(rect);
            return;
        }
        let gap = 8.0;
        let mut best = (1usize, 0.0f32, 0.0f32);
        for cols in 1..=count {
            let rows = count.div_ceil(cols);
            let w = ((size.x - gap * (cols - 1) as f32) / cols as f32)
                .min((size.y - gap * (rows - 1) as f32) / rows as f32 * 16.0 / 9.0);
            if w > best.1 {
                best = (cols, w, w * 9.0 / 16.0);
            }
        }
        let (cols, w, h) = best;
        let rows = count.div_ceil(cols);
        let top = rect.top() + (size.y - (h * rows as f32 + gap * (rows - 1) as f32)) * 0.5;
        for (index, tile) in tiles.into_iter().enumerate() {
            let row = index / cols;
            let col = index % cols;
            let total = (count - row * cols).min(cols);
            let x = rect.left()
                + (size.x - (w * total as f32 + gap * total.saturating_sub(1) as f32)) * 0.5
                + col as f32 * (w + gap);
            self.tile(
                ui,
                tile,
                egui::Rect::from_min_size(
                    egui::pos2(x, top + row as f32 * (h + gap)),
                    egui::vec2(w, h),
                ),
            );
        }
        ui.advance_cursor_after_rect(rect);
    }
    fn tile(&mut self, ui: &mut egui::Ui, tile: Tile, rect: egui::Rect) {
        let (is_stream, member) = match tile {
            Tile::Stream(m) => (true, m),
            Tile::Person(m) => (false, m),
        };
        let id = member.addr.id.to_string();
        let own = id == self.own_id;
        let response = ui.interact(
            rect,
            egui::Id::new(("calltile", &id, is_stream)),
            egui::Sense::click(),
        );
        ui.painter()
            .rect_filled(rect, 7.0, Color32::from_rgb(37, 39, 46));
        if is_stream && let Some(frame) = self.frames.get(&id) {
            let native = egui::vec2(frame.pixels.width() as f32, frame.pixels.height() as f32);
            let scale = (rect.width() / native.x).min(rect.height() / native.y);
            let area = egui::Rect::from_center_size(rect.center(), native * scale);
            ui.scope_builder(egui::UiBuilder::new().max_rect(area), |ui| {
                if let Some(renderer) = self.renderers.get(&id) {
                    renderer.show(ui, frame.clone(), area.size());
                }
            });
        } else {
            bits::avatar_at(
                ui.painter(),
                rect.center(),
                &member.name,
                &id,
                (rect.height() * 0.3).clamp(32.0, 90.0),
                member.presence.speaking,
            );
        }
        if member.presence.speaking && !is_stream {
            ui.painter()
                .rect_stroke(rect, 7.0, Stroke::new(2.0, GREEN), egui::StrokeKind::Inside);
        }
        let name = if own {
            format!("{} (ты)", member.name)
        } else {
            member.name.clone()
        };
        let label = egui::Rect::from_min_size(
            rect.left_bottom() + egui::vec2(8.0, -30.0),
            egui::vec2(
                (name.chars().count() as f32 * 7.0 + 22.0).min(rect.width() - 16.0),
                23.0,
            ),
        );
        bits::badge(ui.painter(), label, &name, Color32::from_black_alpha(170));
        if is_stream {
            bits::badge(
                ui.painter(),
                egui::Rect::from_min_size(
                    rect.right_top() + egui::vec2(-78.0, 8.0),
                    egui::vec2(70.0, 18.0),
                ),
                "В ЭФИРЕ",
                RED,
            );
            if own && let Some(sharing) = &self.sharing {
                ui.painter().text(
                    rect.left_top() + egui::vec2(8.0, 10.0),
                    egui::Align2::LEFT_TOP,
                    sharing.stats.label(),
                    egui::FontId::proportional(10.0),
                    TEXT,
                );
            } else if let Some(player) = self.players.get(&id) {
                ui.painter().text(
                    rect.left_top() + egui::vec2(8.0, 10.0),
                    egui::Align2::LEFT_TOP,
                    player.stats.label(),
                    egui::FontId::proportional(10.0),
                    TEXT,
                );
            }
            if !self.players.contains_key(&id) {
                ui.scope_builder(
                    egui::UiBuilder::new()
                        .max_rect(egui::Rect::from_center_size(
                            rect.center() + egui::vec2(0.0, 45.0),
                            egui::vec2(150.0, 28.0),
                        ))
                        .layout(egui::Layout::top_down(egui::Align::Center)),
                    |ui| {
                        if ui.button("Смотреть трансляцию").clicked() {
                            self.actions.push(Action::Watch(id.clone()));
                        }
                    },
                );
            } else if !self.frames.contains_key(&id) {
                ui.painter().text(
                    rect.center() + egui::vec2(0.0, 55.0),
                    egui::Align2::CENTER_CENTER,
                    "Подключение…",
                    egui::FontId::proportional(12.0),
                    TEXT,
                );
            }
            if !own && self.players.contains_key(&id) {
                let muted = self
                    .settings
                    .stream_volumes
                    .get(&id)
                    .is_some_and(|v| v.muted);
                ui.scope_builder(
                    egui::UiBuilder::new().max_rect(egui::Rect::from_min_size(
                        rect.right_bottom() + egui::vec2(-44.0, -42.0),
                        Vec2::splat(34.0),
                    )),
                    |ui| {
                        let button = bits::icon_button(
                            ui,
                            Icon::Sound,
                            muted,
                            "Звук трансляции · правая кнопка для громкости",
                        );
                        if button.clicked() {
                            self.actions.push(Action::StreamMute(id.clone()));
                        }
                        button.context_menu(|ui| {
                            let volume =
                                self.settings.stream_volumes.entry(id.clone()).or_default();
                            if ui.checkbox(&mut volume.muted, "Без звука").changed()
                                || ui
                                    .add(
                                        egui::Slider::new(&mut volume.volume, 0.0..=2.0)
                                            .text("Громкость"),
                                    )
                                    .changed()
                            {
                                self.actions.push(Action::StreamVolume(id.clone()));
                            }
                        });
                    },
                );
            }
            if response.double_clicked() {
                self.actions.push(Action::Focus(id.clone()));
            }
            response.context_menu(|ui| {
                if ui.button("Увеличить трансляцию").clicked() {
                    self.actions.push(Action::Focus(id.clone()));
                    ui.close();
                }
                if !own
                    && self.players.contains_key(&id)
                    && ui.button("Прекратить просмотр").clicked()
                {
                    self.actions.push(Action::StopWatch(id.clone()));
                    ui.close();
                }
            });
        }
    }
    fn chat(&mut self, ui: &mut egui::Ui) {
        egui::Panel::bottom("composer")
            .frame(egui::Frame::new().fill(BG).inner_margin(10))
            .show(ui, |ui| {
                egui::Frame::new()
                    .fill(Color32::from_rgb(43, 44, 50))
                    .corner_radius(8)
                    .inner_margin(6)
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            if bits::icon_button(ui, Icon::Plus, false, "Прикрепить файл").clicked()
                            {
                                self.actions.push(Action::Attach);
                            }
                            let width = (ui.available_width() - 43.0).max(40.0);
                            let response = ui.add_enabled(
                                self.room_id.is_some(),
                                egui::TextEdit::multiline(&mut self.draft)
                                    .frame(egui::Frame::NONE)
                                    .desired_width(width)
                                    .desired_rows(2)
                                    .char_limit(16_384)
                                    .hint_text("Написать в #общий")
                                    .return_key(Some(egui::KeyboardShortcut::new(
                                        egui::Modifiers::SHIFT,
                                        egui::Key::Enter,
                                    ))),
                            );
                            if response.has_focus()
                                && ui.input(|i| {
                                    i.key_pressed(egui::Key::Enter) && !i.modifiers.shift
                                })
                            {
                                self.actions.push(Action::Send);
                            }
                            if bits::icon_button(ui, Icon::Send, false, "Отправить сообщение")
                                .clicked()
                            {
                                self.actions.push(Action::Send);
                                response.request_focus();
                            }
                        });
                    });
            });
        egui::ScrollArea::vertical()
            .stick_to_bottom(true)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if self.messages.is_empty() {
                    ui.add_space(25.0);
                    ui.heading("Добро пожаловать в #общий");
                    ui.label(
                        RichText::new(
                            "Начало вашей переписки. Здесь можно отправлять сообщения и файлы.",
                        )
                        .color(MUTED),
                    );
                    ui.add_space(20.0);
                }
                for message in &self.messages {
                    ui.add_space(6.0);
                    ui.horizontal_top(|ui| {
                        bits::avatar(ui, &message.name, &message.author, 36.0, false);
                        ui.vertical(|ui| {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(&message.name).strong());
                                let time = chrono::Local
                                    .timestamp_opt(message.timestamp as i64, 0)
                                    .single()
                                    .map(|t| t.format("%H:%M").to_string())
                                    .unwrap_or_default();
                                ui.label(RichText::new(time).size(11.0).color(MUTED));
                            });
                            if !message.text.is_empty() {
                                ui.label(&message.text);
                            }
                            if let Some(file) = &message.attachment {
                                egui::Frame::new()
                                    .fill(Color32::from_rgb(35, 36, 42))
                                    .stroke(Stroke::new(1.0, Color32::from_rgb(52, 53, 60)))
                                    .corner_radius(7)
                                    .inner_margin(12)
                                    .show(ui, |ui| {
                                        ui.label(
                                            RichText::new(&file.name)
                                                .color(Color32::from_rgb(121, 173, 242)),
                                        );
                                        let size = if file.size < 1024 {
                                            format!("{} Б", file.size)
                                        } else if file.size < 1_048_576 {
                                            format!("{:.1} КБ", file.size as f64 / 1024.0)
                                        } else if file.size < 1_073_741_824 {
                                            format!("{:.2} МБ", file.size as f64 / 1_048_576.0)
                                        } else {
                                            format!("{:.2} ГБ", file.size as f64 / 1_073_741_824.0)
                                        };
                                        ui.label(RichText::new(size).size(11.0).color(MUTED));
                                        if let Some(path) = self.downloaded.get(&file.id) {
                                            if ui.small_button("Показать в папке").clicked()
                                            {
                                                self.actions.push(Action::Reveal(path.clone()));
                                            }
                                        } else if message.author == self.own_id {
                                            ui.small("Отправленный файл");
                                        } else if ui.button("Скачать").clicked()
                                            && let Some(handle) = &self.handle
                                        {
                                            let _ = handle.commands.try_send(Command::Download {
                                                peer: message.author.clone(),
                                                attachment: file.clone(),
                                            });
                                        }
                                    });
                            }
                        });
                    });
                }
            });
    }
    fn friend_list(&mut self, ui: &mut egui::Ui) {
        egui::Frame::new().inner_margin(24).show(ui,|ui|{
            ui.heading("Друзья");let online=self.settings.friends.iter().filter(|f|self.friend_online.get(&f.addr.id.to_string())==Some(&true)).count();
            ui.label(RichText::new(format!("В сети: {online} · Всего: {}",self.settings.friends.len())).color(MUTED));ui.add_space(15.0);
            if self.settings.friends.is_empty(){ui.label("Пока нет добавленных друзей");ui.label(RichText::new("Войди в общую комнату и нажми «В друзья» у участника. После принятия запроса друг останется здесь.").color(MUTED));if ui.button("Войти в комнату").clicked(){self.room_dialog=true;}}
            egui::ScrollArea::vertical().show(ui,|ui|{for friend in &self.settings.friends{let id=friend.addr.id.to_string();let online=self.friend_online.get(&id)==Some(&true);
                egui::Frame::new().inner_margin(12).show(ui,|ui|{ui.horizontal(|ui|{bits::avatar(ui,&friend.name,&id,42.0,false);ui.vertical(|ui|{ui.label(RichText::new(&friend.name).strong());ui.label(RichText::new(if online{"В сети"}else{"Не в сети"}).color(if online{GREEN}else{MUTED}));});ui.with_layout(egui::Layout::right_to_left(egui::Align::Center),|ui|{if ui.add_enabled(online,egui::Button::new("Позвонить")).clicked(){self.actions.push(Action::CallFriend(id.clone()));}});});});ui.separator();
            }});
        });
    }
    fn incoming_dialogs(&mut self, ctx: &egui::Context) {
        if let Some((_, profile)) = &self.friend_request {
            let name = profile.name.clone();
            let mut open = true;
            egui::Window::new("Запрос в друзья")
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .default_width(370.0)
                .show(ctx, |ui| {
                    ui.label(format!("{name} хочет добавить тебя в друзья"));
                    ui.add_space(12.0);
                    ui.horizontal(|ui| {
                        if ui.button("Принять").clicked() {
                            self.actions.push(Action::AcceptFriend);
                        }
                        if ui.button("Отклонить").clicked() {
                            self.actions.push(Action::DeclineFriend);
                        }
                    });
                });
            if !open {
                self.actions.push(Action::DeclineFriend);
            }
        }
        if let Some(call) = &self.incoming_call {
            let name = call.name.clone();
            let room = call
                .invite
                .as_ref()
                .map(|i| i.name.clone())
                .unwrap_or_else(|| self.room_name.clone());
            egui::Window::new("Входящий звонок")
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .default_width(380.0)
                .show(ctx, |ui| {
                    ui.vertical_centered(|ui| {
                        bits::avatar(ui, &name, &name, 72.0, false);
                        ui.heading(&name);
                        ui.label(format!("Зовёт в комнату «{room}»"));
                        ui.add_space(14.0);
                        ui.horizontal(|ui| {
                            if ui.add(egui::Button::new("Принять").fill(GREEN)).clicked() {
                                self.actions.push(Action::AcceptCall);
                            }
                            if ui.add(egui::Button::new("Отклонить").fill(RED)).clicked() {
                                self.actions.push(Action::DeclineCall);
                            }
                        });
                    });
                });
        }
    }
    fn main_content(&mut self, ui: &mut egui::Ui) {
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(BG).inner_margin(0))
            .show(ui, |ui| {
                egui::Panel::top("chat_header")
                    .exact_size(48.0)
                    .frame(egui::Frame::new().fill(BG).inner_margin(8))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            bits::paint_icon(
                                ui.painter(),
                                ui.cursor().min + egui::vec2(13.0, 15.0),
                                Icon::Chat,
                                MUTED,
                            );
                            ui.add_space(32.0);
                            ui.label(
                                RichText::new(if self.friends_page {
                                    "Друзья"
                                } else {
                                    "общий"
                                })
                                .strong()
                                .size(16.0),
                            );
                            ui.separator();
                            ui.label(
                                RichText::new(if self.room_name.is_empty() {
                                    "Своя компания"
                                } else {
                                    &self.room_name
                                })
                                .color(MUTED),
                            );
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if bits::icon_button(
                                        ui,
                                        Icon::People,
                                        false,
                                        "Показать / скрыть участников",
                                    )
                                    .clicked()
                                    {
                                        self.settings.show_members = !self.settings.show_members;
                                    }
                                    if self.handle.is_some() && ui.button("Пригласить").clicked()
                                    {
                                        self.invite_dialog = true;
                                    }
                                    if self.handle.is_some() && ui.button("Позвонить").clicked()
                                    {
                                        self.actions.push(Action::CallRoom);
                                    }
                                },
                            );
                        });
                    });
                if !self.status.is_empty() {
                    egui::Frame::new()
                        .fill(Color32::from_rgb(67, 49, 35))
                        .inner_margin(8)
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(&self.status);
                                if ui.small_button("Закрыть").clicked() {
                                    self.status.clear();
                                }
                            });
                        });
                }
                if self.friends_page {
                    self.friend_list(ui);
                    return;
                }
                if self.handle.is_none() {
                    ui.centered_and_justified(|ui| {
                        ui.vertical_centered(|ui| {
                            ui.heading("Собирайтесь у костра");
                            ui.label("Создай комнату или войди по приглашению друзей");
                            if ui.button("Добавить комнату").clicked() {
                                self.room_dialog = true;
                            }
                        });
                    });
                    return;
                }
                let call_active = self.voice_page
                    || self.in_voice
                    || self
                        .members
                        .iter()
                        .any(|m| m.presence.sharing || m.presence.voice);
                if call_active {
                    let height = (ui.available_height() * 0.52).clamp(190.0, 480.0);
                    egui::Panel::top("call_stage")
                        .exact_size(height + 49.0)
                        .frame(
                            egui::Frame::new()
                                .fill(Color32::from_rgb(5, 5, 7))
                                .inner_margin(8),
                        )
                        .resizable(true)
                        .show(ui, |ui| {
                            let space = egui::vec2(
                                ui.available_width(),
                                (ui.available_height() - 47.0).max(80.0),
                            );
                            self.stage(ui, space);
                            ui.add_space(5.0);
                            self.call_controls(ui);
                        });
                }
                egui::Frame::new()
                    .inner_margin(10)
                    .show(ui, |ui| self.chat(ui));
            });
    }
    fn dialogs(&mut self, ctx: &egui::Context) {
        self.incoming_dialogs(ctx);
        if self.room_dialog {
            let mut open = true;
            egui::Window::new("Добавить комнату")
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .default_width(440.0)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    ui.heading("Собственная компания друзей");
                    ui.label("Название новой комнаты");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.create_name)
                            .char_limit(60)
                            .desired_width(f32::INFINITY),
                    );
                    if ui.button("Создать комнату").clicked() {
                        self.actions.push(Action::Create);
                    }
                    ui.add_space(15.0);
                    ui.separator();
                    ui.heading("Есть приглашение?");
                    ui.add(
                        egui::TextEdit::multiline(&mut self.invite_input)
                            .desired_rows(3)
                            .desired_width(f32::INFINITY)
                            .hint_text("Вставь приглашение друга"),
                    );
                    if ui.button("Присоединиться").clicked() {
                        self.actions.push(Action::Join);
                    }
                });
            self.room_dialog &= open;
        }
        if self.invite_dialog {
            let mut open = true;
            egui::Window::new("Пригласить друзей")
                .open(&mut open)
                .collapsible(false)
                .default_width(440.0)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    ui.label(format!("Комната «{}»", self.room_name));
                    ui.label("Отправь это приглашение своим друзьям");
                    let mut code = self.invite_output.clone();
                    ui.add(
                        egui::TextEdit::multiline(&mut code)
                            .desired_rows(4)
                            .desired_width(f32::INFINITY),
                    );
                    if ui.button("Скопировать приглашение").clicked() {
                        ctx.copy_text(self.invite_output.clone());
                        self.status = "Приглашение скопировано".into();
                    }
                });
            self.invite_dialog &= open;
        }
        if self.share_dialog {
            let mut open = true;
            egui::Window::new("Демонстрация экрана")
                .open(&mut open)
                .collapsible(false)
                .default_width(480.0)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    ui.label("Что показать друзьям?");
                    if self.sources.is_empty() {
                        ui.label(if self.source_loading.is_some() {
                            "Ищем экраны и окна…"
                        } else {
                            "Нет доступных экранов или окон"
                        });
                    } else {
                        egui::ComboBox::from_id_salt("share_source")
                            .width(430.0)
                            .selected_text(&self.sources[self.selected_source].0)
                            .show_ui(ui, |ui| {
                                for (i, (name, _)) in self.sources.iter().enumerate() {
                                    ui.selectable_value(&mut self.selected_source, i, name);
                                }
                            });
                        ui.add_space(10.0);
                        ui.label("Частота кадров");
                        ui.horizontal(|ui| {
                            ui.selectable_value(&mut self.settings.screen_fps, 30, "30 кадров/с");
                            ui.selectable_value(&mut self.settings.screen_fps, 60, "60 кадров/с");
                        });
                        ui.add(
                            egui::Slider::new(&mut self.settings.screen_mbps, 5..=100)
                                .text("Мбит/с"),
                        );
                        ui.label(
                            RichText::new("Исходное разрешение до 4K — без уменьшения")
                                .color(MUTED),
                        );
                        ui.checkbox(
                            &mut self.settings.share_audio,
                            "Передавать звук демонстрации",
                        );
                        ui.add_space(12.0);
                        if ui.button("Начать трансляцию").clicked() {
                            self.actions.push(Action::StartShare);
                        }
                    }
                });
            self.share_dialog &= open;
        }
        if self.settings_dialog {
            let mut open = true;
            egui::Window::new("Настройки Campfire")
                .open(&mut open)
                .collapsible(false)
                .default_width(450.0)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    ui.heading("Профиль");
                    ui.label("Твоё имя");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.settings.name)
                            .char_limit(40)
                            .desired_width(f32::INFINITY),
                    );
                    if ui.button("Взять ник Steam").clicked() {
                        self.actions.push(Action::SteamName);
                    }
                    if self.handle.is_some() {
                        ui.small("Новое имя будет видно после следующего входа в комнату");
                    }
                    ui.add_space(12.0);
                    ui.separator();
                    ui.heading("Голос и звук");
                    device_picker(
                        ui,
                        "input",
                        "Микрофон",
                        &mut self.settings.input_device,
                        &self.input_devices,
                    );
                    device_picker(
                        ui,
                        "output",
                        "Наушники или колонки",
                        &mut self.settings.output_device,
                        &self.output_devices,
                    );
                    ui.checkbox(&mut self.settings.push_to_talk, "Говорить при удержании F8");
                    ui.small("Устройства меняются после переподключения к звонку");
                    ui.add_space(12.0);
                    if ui.button("Готово").clicked() {
                        self.save_settings();
                        self.settings_dialog = false;
                    }
                });
            if !open {
                self.settings_dialog = false;
                self.save_settings();
            }
        }
    }
}
impl eframe::App for Campfire {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll();
        ctx.request_repaint_after(Duration::from_millis(
            if !self.players.is_empty() || self.sharing.is_some() {
                8
            } else if self.in_voice {
                10
            } else {
                100
            },
        ));
    }
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            if self.fullscreen {
                self.actions.push(Action::ToggleFull);
            } else {
                self.focus = None;
                self.room_dialog = false;
                self.share_dialog = false;
                self.invite_dialog = false;
                self.settings_dialog = false;
            }
        }
        if ui.input(|i| i.key_pressed(egui::Key::F11)) {
            self.actions.push(Action::ToggleFull);
        }
        if self.fullscreen {
            egui::CentralPanel::default()
                .frame(egui::Frame::new().fill(Color32::BLACK).inner_margin(10))
                .show(ui, |ui| {
                    egui::Panel::bottom("full_controls")
                        .exact_size(60.0)
                        .frame(egui::Frame::new().fill(Color32::BLACK).inner_margin(10))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                if bits::icon_button(ui, Icon::Back, false, "Вернуться к переписке")
                                    .clicked()
                                {
                                    self.actions.push(Action::ToggleFull);
                                }
                                self.call_controls(ui);
                            });
                        });
                    self.stage(ui, ui.available_size());
                });
        } else {
            self.rail(ui);
            self.channels(ui);
            if self.settings.show_members {
                self.member_list(ui);
            }
            self.main_content(ui);
        }
        self.dialogs(ui.ctx());
        self.apply(ui.ctx());
    }
    fn on_exit(&mut self, gl: Option<&eframe::glow::Context>) {
        self.leave_room();
        if let Some(gl) = gl {
            for (_, mut renderer) in self.renderers.drain() {
                renderer.destroy(gl);
            }
        }
        self.save_settings();
    }
}
fn device_picker(
    ui: &mut egui::Ui,
    id: &str,
    label: &str,
    selected: &mut String,
    devices: &crate::audio::DeviceList,
) {
    ui.label(label);
    let name = devices
        .iter()
        .find(|(id, _)| id == selected)
        .map(|(_, name)| name.as_str())
        .unwrap_or("По умолчанию");
    egui::ComboBox::from_id_salt(id)
        .width(390.0)
        .selected_text(name)
        .show_ui(ui, |ui| {
            ui.selectable_value(selected, String::new(), "По умолчанию");
            for (id, name) in devices {
                ui.selectable_value(selected, id.clone(), name);
            }
        });
}
