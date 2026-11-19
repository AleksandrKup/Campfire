use crate::call_states::{CallOutcome, CallPhase, CallSignal, CallTarget};
use crate::settings_ui::{self, SettingsPage};
use crate::{
    network::{self, ChatMessage, Command, Event, Invite, Member, Presence, RoomHandle},
    storage::DataPaths,
    ui_bits::{
        self as interface_components, ACCENT, BACKGROUND_COLOR, GREEN, Icon, MUTED, RAIL_COLOR,
        RED, SIDEBAR_COLOR, SURFACE, TEXT,
    },
};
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
pub(crate) struct Settings {
    schema_version: u32,
    #[serde(flatten)]
    extra: HashMap<String, serde_json::Value>,
    close_to_tray: bool,
    reduced_motion: bool,
    chat_density: crate::chat_layout::ChatDensity,
    panel_widths: crate::panel_widths::PanelWidths,
    notification_sounds: crate::notification_sounds::NotificationPreferences,
    name: String,
    input_device: String,
    output_device: String,
    microphone_gain_percent: u16,
    voice_activation: crate::voice_activation::VoiceActivation,
    push_to_talk: bool,
    talk_shortcut: crate::talk_shortcut::TalkShortcut,
    last_invite: String,
    #[serde(rename = "screen_fps")]
    screen_frames_per_second: u32,
    #[serde(rename = "screen_mbps")]
    screen_megabits_per_second: u32,
    share_audio: bool,
    rooms: Vec<SavedRoom>,
    favorite_rooms: HashSet<String>,
    room_filter: crate::room_views::RoomFilter,
    only_streams: bool,
    show_members: bool,
    stream_volumes: HashMap<String, StreamVolume>,
    voice_volumes: HashMap<String, u16>,
    drafts: crate::chat_drafts::ChatDrafts,
    favorite_friends: HashSet<String>,
    friend_filter: crate::friend_views::FriendFilter,
    friends: Vec<crate::contacts::Friend>,
    missed_calls: crate::missed_calls::MissedCalls,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            schema_version: 1,
            extra: HashMap::new(),
            close_to_tray: false,
            reduced_motion: false,
            chat_density: crate::chat_layout::ChatDensity::default(),
            panel_widths: crate::panel_widths::PanelWidths::default(),
            notification_sounds: crate::notification_sounds::NotificationPreferences::default(),
            name: String::new(),
            input_device: String::new(),
            output_device: String::new(),
            microphone_gain_percent: 100,
            voice_activation: crate::voice_activation::VoiceActivation::default(),
            push_to_talk: false,
            talk_shortcut: crate::talk_shortcut::TalkShortcut::default(),
            last_invite: String::new(),
            screen_frames_per_second: 60,
            screen_megabits_per_second: 40,
            share_audio: true,
            rooms: vec![],
            favorite_rooms: HashSet::new(),
            room_filter: crate::room_views::RoomFilter::All,
            only_streams: false,
            show_members: true,
            stream_volumes: HashMap::new(),
            voice_volumes: HashMap::new(),
            drafts: crate::chat_drafts::ChatDrafts::default(),
            favorite_friends: HashSet::new(),
            friend_filter: crate::friend_views::FriendFilter::All,
            friends: vec![],
            missed_calls: crate::missed_calls::MissedCalls::default(),
        }
    }
}
pub(crate) fn load_settings(
    directory: &std::path::Path,
) -> anyhow::Result<crate::storage::LoadedJson<Settings>> {
    // Check the version before decoding fields whose types a future release may
    // change. Otherwise an unsupported profile could be mistaken for corruption.
    for filename in ["settings.json", "settings.backup.json"] {
        if let Ok(bytes) = std::fs::read(directory.join(filename))
            && let Ok(header) = serde_json::from_slice::<serde_json::Value>(&bytes)
            && let Some(version) = header
                .get("schema_version")
                .and_then(|value| value.as_u64())
        {
            anyhow::ensure!(
                version <= 1,
                "Профиль создан более новой версией Campfire. Обновите приложение; настройки сохранены без изменений."
            );
        }
    }
    let mut loaded = crate::storage::load_json_recover::<Settings>(
        &directory.join("settings.json"),
        |settings| {
            anyhow::ensure!(
                settings.schema_version <= 1,
                "Профиль создан более новой версией Campfire. Обновите приложение; настройки сохранены без изменений."
            );
            Ok(())
        },
    )?;
    loaded.value.schema_version = 1;
    loaded.value.missed_calls.truncate();
    Ok(loaded)
}

enum Action {
    ExportDiagnostics,
    Create,
    Join,
    SelectRoom(usize),
    LeaveRoom,
    JoinVoice,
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
    VoiceVolume(String),
    ToggleFavorite(String),
    ToggleFavoriteRoom(String),
    Focus(String),
    ToggleFull,
    Attach,
    Send,
    ReplyTo(crate::chat_replies::ReplyReference),
    Reveal(std::path::PathBuf),
    SteamName,
    AddFriend(String),
    AcceptFriend,
    DeclineFriend,
    CallRoom,
    CallFriend(String),
    CancelInvitation(CallTarget),
    DismissInvitation(CallTarget),
    JumpToMessage { room_id: String, message_id: String },
    AcceptCall,
    DeclineCall,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum RoomEntry {
    #[default]
    Create,
    Join,
}
struct IncomingCall {
    name: String,
    invite: Option<Invite>,
    target: CallTarget,
    call_id: Option<String>,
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
    diagnostic_report: Option<std::path::PathBuf>,
    settings: Settings,
    handle: Option<RoomHandle>,
    members: Vec<Member>,
    connection_status: HashMap<String, crate::connection_status::ConnectionStatus>,
    messages: Vec<ChatMessage>,
    seen: HashSet<String>,
    downloaded: HashMap<String, std::path::PathBuf>,
    downloads: HashMap<String, Arc<crate::file_transfer::TransferProgress>>,
    file_verifications: HashMap<String, crate::file_transfer::VerificationStatus>,
    own_id: String,
    room_id: Option<String>,
    room_name: String,
    pending_room_name: Option<String>,
    invite_output: String,
    invite_input: String,
    draft: String,
    reply_to: Option<crate::chat_replies::ReplyReference>,
    status: String,
    search: String,
    audio: Option<crate::audio::Audio>,
    microphone_check: Option<crate::microphone_check::MicrophoneCheck>,
    last_microphone_clip: Option<Instant>,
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
    frames: HashMap<String, Arc<crate::video::DecodedVideoFrame>>,
    renderers: HashMap<String, crate::video_gl::Renderer>,
    graphics_context: Option<Arc<eframe::glow::Context>>,
    input_devices: crate::audio::DeviceList,
    output_devices: crate::audio::DeviceList,
    actions: Vec<Action>,
    file_drop: crate::file_drop::FileDrop,
    chat_media: crate::chat_media::ChatMediaPicker,
    chat_search: crate::chat_search::ChatSearch,
    profile_card: Option<crate::profile_card::ProfileCard>,
    message_scroll_target: Option<String>,
    message_highlight: Option<(String, Instant)>,
    room_dialog: bool,
    room_entry: RoomEntry,
    invalid_room_invite: bool,
    settings_dialog: bool,
    settings_page: SettingsPage,
    invite_dialog: bool,
    share_dialog: bool,
    new_room_name: String,
    fullscreen: bool,
    fullscreen_controls: crate::fullscreen_controls::FullscreenControls,
    focus: Option<String>,
    voice_page: bool,
    brand: egui::TextureHandle,
    context: egui::Context,
    contacts: crate::contacts::Service,
    contact_address: Option<iroh::EndpointAddr>,
    friend_online: HashMap<String, bool>,
    friend_request: Option<(String, crate::contacts::Friend)>,
    pending_friends: HashMap<String, String>,
    friends_page: bool,
    missed_calls_dialog: bool,
    incoming_call: Option<IncomingCall>,
    ring_tick: Instant,
    pending_friend_call: Option<String>,
    outgoing_calls: crate::call_states::OutgoingCalls,
    cancelled_incoming: crate::call_states::CancelledIncomingCalls,
    queued_room_call: Option<String>,
    join_voice_when_ready: bool,
    settings_changed_at: Option<Instant>,
    window_preferences: crate::window_preferences::WindowPreferences,
    friend_search: String,
    desktop: Option<crate::desktop_integration::DesktopIntegration>,
    exiting: bool,
    talk_gate: crate::talk_shortcut::TalkGate,
}
impl Campfire {
    pub fn new(
        creation_context: &eframe::CreationContext<'_>,
        paths: DataPaths,
        loaded_settings: crate::storage::LoadedJson<Settings>,
        mut window_preferences: crate::window_preferences::WindowPreferences,
    ) -> Self {
        interface_components::apply_theme(&creation_context.egui_ctx);
        let chat_media = crate::chat_media::ChatMediaPicker::new(paths.root.join("Media"));
        let mut settings = loaded_settings.value;
        crate::interface_motion::apply(&creation_context.egui_ctx, settings.reduced_motion);
        let status = [loaded_settings.notice, window_preferences.take_notice()]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" ");
        settings.talk_shortcut.normalize();
        settings.microphone_gain_percent = settings.microphone_gain_percent.min(200);
        settings.voice_activation.normalize();
        settings.panel_widths.normalize();
        settings.notification_sounds.volume_percent =
            settings.notification_sounds.volume_percent.min(100);
        if settings.name.trim().is_empty() {
            settings.name = crate::steam::nickname().unwrap_or_else(|| "Друг".into());
        }
        if ![30, 60].contains(&settings.screen_frames_per_second) {
            settings.screen_frames_per_second = 60;
        }
        settings.screen_megabits_per_second = settings.screen_megabits_per_second.clamp(5, 100);
        for volume in settings.voice_volumes.values_mut() {
            *volume = (*volume).min(200);
        }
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
        creation_context
            .egui_ctx
            .send_viewport_cmd(egui::ViewportCommand::Title(format!(
                "{} — Campfire",
                settings.name
            )));
        let brand = creation_context.egui_ctx.load_texture(
            "Campfire",
            egui::ColorImage::from_rgba_unmultiplied(
                [64, 64],
                include_bytes!("../assets/Campfire.rgba"),
            ),
            egui::TextureOptions::LINEAR,
        );
        window_preferences.restore(creation_context);
        let (desktop, desktop_status) = match crate::desktop_integration::DesktopIntegration::new(
            creation_context,
            &creation_context.egui_ctx,
        ) {
            Ok(desktop) => (Some(desktop), String::new()),
            Err(error) => (None, format!("Трей недоступен: {error:#}")),
        };
        Self {
            desktop,
            exiting: false,
            talk_gate: crate::talk_shortcut::TalkGate::default(),
            paths,
            diagnostic_report: None,
            settings,
            handle: None,
            members: vec![],
            connection_status: HashMap::new(),
            messages: vec![],
            seen: HashSet::new(),
            downloaded: HashMap::new(),
            downloads: HashMap::new(),
            file_verifications: HashMap::new(),
            own_id: String::new(),
            room_id: None,
            room_name: String::new(),
            pending_room_name: None,
            invite_output: String::new(),
            invite_input: String::new(),
            draft: String::new(),
            reply_to: None,
            status: [status, desktop_status]
                .into_iter()
                .filter(|message| !message.is_empty())
                .collect::<Vec<_>>()
                .join(" "),
            search: String::new(),
            audio: None,
            microphone_check: None,
            last_microphone_clip: None,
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
            graphics_context: creation_context.gl.clone(),
            input_devices,
            output_devices,
            actions: vec![],
            file_drop: crate::file_drop::FileDrop::default(),
            chat_media,
            chat_search: crate::chat_search::ChatSearch::default(),
            profile_card: None,
            message_scroll_target: None,
            message_highlight: None,
            room_dialog: false,
            room_entry: RoomEntry::default(),
            invalid_room_invite: false,
            settings_dialog: false,
            settings_page: SettingsPage::default(),
            invite_dialog: false,
            share_dialog: false,
            new_room_name: "Своя компания".into(),
            fullscreen: false,
            fullscreen_controls: crate::fullscreen_controls::FullscreenControls::default(),
            focus: None,
            voice_page: false,
            brand,
            context: creation_context.egui_ctx.clone(),
            contacts,
            contact_address: None,
            friend_online: HashMap::new(),
            friend_request: None,
            pending_friends: HashMap::new(),
            friends_page: false,
            missed_calls_dialog: false,
            incoming_call: None,
            ring_tick: Instant::now() - Duration::from_secs(5),
            pending_friend_call: None,
            outgoing_calls: crate::call_states::OutgoingCalls::default(),
            cancelled_incoming: crate::call_states::CancelledIncomingCalls::default(),
            queued_room_call: None,
            join_voice_when_ready: false,
            settings_changed_at: None,
            window_preferences,
            friend_search: String::new(),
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
        if let Err(error) =
            crate::storage::save_json(&self.paths.settings.join("settings.json"), &self.settings)
        {
            eprintln!("settings: {error:#}");
            self.status = "Не удалось сохранить настройки".into();
        }
    }
    fn connect(&mut self, invite: Option<Invite>, name: Option<String>) {
        self.leave_room();
        self.pending_room_name = name;
        self.messages.clear();
        self.seen.clear();
        self.downloaded.clear();
        self.downloads.clear();
        self.file_verifications.clear();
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
    fn apply_audio_device_preferences(&mut self) {
        let Some(audio) = &mut self.audio else { return };
        let mut changed = false;
        if audio.output_device_id() != self.settings.output_device {
            let previous = audio.output_device_id().to_owned();
            match audio.change_output(&self.settings.output_device) {
                Ok(()) => self.status = "Устройство вывода изменено".into(),
                Err(error) => {
                    self.settings.output_device = previous;
                    self.status = format!("Не удалось сменить устройство вывода: {error:#}");
                }
            }
            changed = true;
        }
        if self.in_voice
            && audio.input_device_id() != Some(self.settings.input_device.as_str())
            && let Some(handle) = &self.handle
        {
            let previous = audio.input_device_id().unwrap_or_default().to_owned();
            match audio.microphone(handle.audio.clone(), &self.settings.input_device, true) {
                Ok(()) => self.status = "Микрофон изменён".into(),
                Err(error) => {
                    self.settings.input_device = previous;
                    self.status = format!("Не удалось сменить микрофон: {error:#}");
                }
            }
            changed = true;
        }
        if changed {
            self.settings_changed_at = Some(Instant::now());
        }
    }
    fn ensure_audio_output(&mut self) -> anyhow::Result<()> {
        if self.audio.is_none() {
            self.audio = Some(crate::audio::Audio::open(&self.settings.output_device)?);
        }
        if let Some(audio) = &self.audio {
            audio.microphone_gain(self.settings.microphone_gain_percent);
            audio.set_voice_activation(self.effective_voice_activation());
        }
        Ok(())
    }
    fn join_voice_channel(&mut self) -> anyhow::Result<()> {
        self.microphone_check.take();
        if self.in_voice {
            self.voice_page = true;
            self.friends_page = false;
            return Ok(());
        }
        self.ensure_audio_output()?;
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
        self.microphone_check.take();
        self.cancel_pending_invitations();
        self.talk_gate = crate::talk_shortcut::TalkGate::default();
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
        self.chat_media.reset_room();
        self.chat_search.reset_room();
        self.profile_card = None;
        self.message_scroll_target = None;
        self.message_highlight = None;
        self.remember_draft();
        self.draft.clear();
        self.reply_to = None;
        self.end_call();
        self.handle.take();
        self.members.clear();
        self.connection_status.clear();
        self.room_id = None;
        self.room_name.clear();
        self.invite_output.clear();
        self.last_presence = Presence::default();
        self.missed_calls_dialog = false;
    }
    fn remove_view(&mut self, id: &str) {
        self.players.remove(id);
        self.frames.remove(id);
        if let Some(mut renderer) = self.renderers.remove(id)
            && let Some(graphics_context) = &self.graphics_context
        {
            renderer.destroy(graphics_context);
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
    fn watch_stream(&mut self, id: String) -> anyhow::Result<()> {
        self.ensure_audio_output()?;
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
        self.apply_stream_volume(&id);
        Ok(())
    }
    fn apply_stream_volume(&self, id: &str) {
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
            self.settings.screen_frames_per_second,
            self.settings.screen_megabits_per_second,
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
        if self.draft.trim().is_empty() && self.chat_media.selected().is_none() {
            return;
        }
        if self.draft.trim_end().len() > network::MAX_CHAT_MESSAGE_BYTES {
            self.status = "Сообщение слишком длинное. Сократи текст или отправь его файлом".into();
            return;
        }
        if let Some(handle) = &self.handle {
            match handle.commands.try_send(Command::Text {
                text: self.draft.trim_end().to_owned(),
                media: self.chat_media.selected().cloned(),
                reply_to: self.reply_to.clone(),
            }) {
                Ok(()) => {
                    self.draft.clear();
                    self.reply_to = None;
                    self.chat_media.clear_selection();
                    self.chat_media.close_panel();
                    self.remember_draft();
                }
                Err(_) => self.status = "Сообщение не отправлено. Проверь соединение".into(),
            }
        }
    }
    fn own_contact(&self, token: String) -> anyhow::Result<crate::contacts::Friend> {
        Ok(crate::contacts::Friend {
            name: self.settings.name.clone(),
            address: self
                .contact_address
                .clone()
                .ok_or_else(|| anyhow::anyhow!("Список друзей ещё подключается"))?,
            room_peer: self.own_id.clone(),
            token,
        })
    }
    fn remember_draft(&mut self) {
        if let Some(room_id) = &self.room_id
            && self.settings.drafts.remember(room_id, &self.draft)
        {
            self.settings_changed_at = Some(Instant::now());
        }
    }
    fn store_friend(&mut self, friend: crate::contacts::Friend) {
        if let Some(saved) = self
            .settings
            .friends
            .iter_mut()
            .find(|saved_friend| saved_friend.address.id == friend.address.id)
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
    fn send_call_outcome(
        &self,
        target: &CallTarget,
        call_id: Option<String>,
        outcome: CallOutcome,
    ) -> anyhow::Result<()> {
        let signal = call_id.map(|call_id| CallSignal { call_id, outcome });
        match target {
            CallTarget::Contact(friend) => {
                self.contacts
                    .commands
                    .try_send(crate::contacts::Command::Answer {
                        friend: friend.clone(),
                        accepted: outcome == CallOutcome::Accepted,
                        signal,
                    })?
            }
            CallTarget::RoomPeer(peer) => {
                if let Some(signal) = signal
                    && let Some(handle) = &self.handle
                {
                    handle.commands.try_send(Command::CallSignal {
                        peer: peer.clone(),
                        signal,
                    })?;
                }
            }
        }
        Ok(())
    }
    fn cancel_pending_invitations(&mut self) {
        let targets = self
            .outgoing_calls
            .entries
            .keys()
            .cloned()
            .collect::<Vec<_>>();
        for target in targets {
            if let Some(signal) = self.outgoing_calls.cancel(&target) {
                let _ = self.send_call_outcome(&target, Some(signal.call_id), signal.outcome);
            }
        }
        self.outgoing_calls.entries.clear();
        if let Some(call) = self.incoming_call.take() {
            let _ = self.send_call_outcome(&call.target, call.call_id, CallOutcome::Declined);
        }
        self.pending_friend_call = None;
        self.join_voice_when_ready = false;
        self.queued_room_call = None;
    }
    fn answer_call(&mut self, outcome: CallOutcome) -> anyhow::Result<()> {
        let Some(call) = self.incoming_call.take() else {
            return Ok(());
        };
        if outcome == CallOutcome::Expired {
            self.record_missed_call(&call, crate::missed_calls::MissedReason::Expired);
        }
        if let Some(audio) = &self.audio {
            audio.remove_peer("__ring");
        }
        if let Err(error) = self.send_call_outcome(&call.target, call.call_id.clone(), outcome) {
            self.status = error.to_string();
        }
        if outcome == CallOutcome::Accepted {
            self.missed_calls_dialog = false;
            if let Some(invite) = call.invite
                && self.room_id.as_ref() != Some(&invite.room_id())
            {
                self.connect(Some(invite), None);
                self.join_voice_when_ready = true;
            } else {
                self.join_voice_channel()?;
            }
        }
        Ok(())
    }
    fn receive_call(
        &mut self,
        target: CallTarget,
        name: String,
        invite: Option<Invite>,
        call_id: Option<String>,
    ) {
        if let Some(id) = &call_id
            && (self.settings.missed_calls.contains(&target, id)
                || self
                    .cancelled_incoming
                    .contains(&target, id, Instant::now()))
        {
            return;
        }
        if self.in_voice
            && invite
                .as_ref()
                .is_none_or(|invite| self.room_id.as_ref() == Some(&invite.room_id()))
        {
            let _ = self.send_call_outcome(&target, call_id, CallOutcome::Accepted);
            return;
        }
        if let Some(current) = &self.incoming_call
            && current.target == target
            && current.call_id == call_id
        {
            return;
        }
        if self.in_voice
            || self.incoming_call.is_some()
            || self
                .outgoing_calls
                .entries
                .values()
                .any(|call| call.phase.active())
        {
            let _ = self.send_call_outcome(&target, call_id, CallOutcome::Busy);
            return;
        }
        self.incoming_call = Some(IncomingCall {
            name,
            invite,
            target,
            call_id,
            expires: Instant::now() + Duration::from_secs(30),
        });
        self.ring_tick = Instant::now() - Duration::from_secs(5);
    }
    fn receive_call_answer(
        &mut self,
        target: CallTarget,
        signal: Option<CallSignal>,
        accepted: bool,
    ) {
        if let Some(signal) = &signal
            && matches!(
                signal.outcome,
                CallOutcome::Cancelled | CallOutcome::Expired
            )
        {
            self.cancelled_incoming.remember(
                target.clone(),
                signal.call_id.clone(),
                Instant::now(),
            );
            if self.incoming_call.as_ref().is_some_and(|call| {
                call.target == target && call.call_id.as_ref() == Some(&signal.call_id)
            }) && let Some(call) = self.incoming_call.take()
            {
                let reason = if signal.outcome == CallOutcome::Cancelled {
                    crate::missed_calls::MissedReason::CallerEnded
                } else {
                    crate::missed_calls::MissedReason::Expired
                };
                self.record_missed_call(&call, reason);
                if let Some(audio) = &self.audio {
                    audio.remove_peer("__ring");
                }
            }
        }
        self.outgoing_calls
            .answer(&target, signal.as_ref(), accepted);
    }
    fn clear_disconnected_incoming(&mut self, target: &CallTarget) {
        if self
            .incoming_call
            .as_ref()
            .is_some_and(|call| &call.target == target)
            && let Some(call) = self.incoming_call.take()
        {
            self.record_missed_call(&call, crate::missed_calls::MissedReason::Disconnected);
            if let Some(call_id) = call.call_id {
                self.cancelled_incoming
                    .remember(target.clone(), call_id, Instant::now());
            }
            if let Some(audio) = &self.audio {
                audio.remove_peer("__ring");
            }
        }
    }
    fn record_missed_call(
        &mut self,
        call: &IncomingCall,
        reason: crate::missed_calls::MissedReason,
    ) {
        if self.settings.missed_calls.record(
            &call.target,
            call.call_id.as_deref(),
            &call.name,
            network::timestamp(),
            reason,
        ) {
            self.settings_changed_at = Some(Instant::now());
        }
    }
    fn send_friend_invitation(&mut self, friend: &str) -> anyhow::Result<()> {
        let target = CallTarget::Contact(friend.into());
        let Some(call) = self
            .outgoing_calls
            .entries
            .get(&target)
            .filter(|call| call.phase.active())
        else {
            return Ok(());
        };
        let call_id = call.call_id.clone();
        let invite = Invite::parse(&self.invite_output)?;
        if let Err(error) = self
            .contacts
            .commands
            .try_send(crate::contacts::Command::Call {
                friend: friend.into(),
                invite,
                call_id: Some(call_id.clone()),
            })
        {
            self.outgoing_calls.failed(&target, &call_id);
            return Err(error.into());
        }
        Ok(())
    }
    fn call_friend(&mut self, id: String) -> anyhow::Result<()> {
        let friend = self
            .settings
            .friends
            .iter()
            .find(|friend| friend.address.id.to_string() == id)
            .cloned()
            .ok_or_else(|| anyhow::anyhow!("Друг не найден"))?;
        if self.members.iter().any(|member| {
            member.address.id.to_string() == friend.room_peer && member.presence.voice
        }) {
            return self.join_voice_channel();
        }
        let target = CallTarget::Contact(id.clone());
        if self.outgoing_calls.active(&target) {
            self.voice_page = true;
            return Ok(());
        }
        anyhow::ensure!(
            self.friend_online.get(&id) == Some(&true),
            "Друг сейчас не в сети"
        );
        anyhow::ensure!(
            self.pending_friend_call.is_none(),
            "Комната для звонка ещё подключается"
        );
        let call_id = network::random_id();
        if self.room_id.is_none() {
            self.connect(None, Some(format!("Звонок с {}", friend.name)));
            self.outgoing_calls
                .start(target, friend.name, call_id, Instant::now(), None);
            self.pending_friend_call = Some(id);
            self.join_voice_when_ready = true;
        } else {
            self.join_voice_channel()?;
            self.outgoing_calls
                .start(target, friend.name, call_id, Instant::now(), None);
            self.send_friend_invitation(&id)?;
        }
        Ok(())
    }
    fn poll_contacts(&mut self) {
        while let Ok(event) = self.contacts.events.try_recv() {
            match event {
                crate::contacts::Event::Ready(address) => {
                    self.contact_address = Some(address.clone());
                    if let Some(handle) = &self.handle {
                        let _ = handle.commands.try_send(Command::Contact(address));
                    }
                }
                crate::contacts::Event::Online {
                    id,
                    online,
                    name,
                    address,
                } => {
                    self.friend_online.insert(id.clone(), online);
                    if !online {
                        self.clear_disconnected_incoming(&CallTarget::Contact(id.clone()));
                    }
                    let mut changed = false;
                    if let Some(friend) = self
                        .settings
                        .friends
                        .iter_mut()
                        .find(|friend| friend.address.id.to_string() == id)
                    {
                        let name = name.chars().take(40).collect::<String>();
                        if friend.name != name {
                            friend.name = name;
                            changed = true;
                        }
                        if let Some(address) = address
                            && friend.address != address
                        {
                            friend.address = address;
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
                crate::contacts::Event::Call {
                    id,
                    name,
                    invite,
                    call_id,
                } => self.receive_call(CallTarget::Contact(id), name, Some(invite), call_id),
                crate::contacts::Event::Answer {
                    id,
                    accepted,
                    signal,
                } => self.receive_call_answer(CallTarget::Contact(id), signal, accepted),
                crate::contacts::Event::CallDelivered {
                    id,
                    call_id,
                    structured,
                } => {
                    let target = CallTarget::Contact(id);
                    if let Some(signal) =
                        self.outgoing_calls.delivered(&target, &call_id, structured)
                    {
                        let _ =
                            self.send_call_outcome(&target, Some(signal.call_id), signal.outcome);
                    }
                }
                crate::contacts::Event::CallFailed { id, call_id } => self
                    .outgoing_calls
                    .failed(&CallTarget::Contact(id), &call_id),
                crate::contacts::Event::Status(status) => self.status = status,
            }
        }
        if self
            .incoming_call
            .as_ref()
            .is_some_and(|call| Instant::now() >= call.expires)
        {
            let _ = self.answer_call(CallOutcome::Expired);
        }
        for (target, signal) in self.outgoing_calls.expire(Instant::now()) {
            let _ = self.send_call_outcome(&target, Some(signal.call_id), signal.outcome);
        }
        if self.pending_friend_call.as_ref().is_some_and(|friend| {
            !self
                .outgoing_calls
                .active(&CallTarget::Contact(friend.clone()))
        }) {
            self.pending_friend_call = None;
            self.join_voice_when_ready = false;
        }
        if self.incoming_call.is_some() && self.ring_tick.elapsed() > Duration::from_secs(3) {
            if self.settings.notification_sounds.ringtone
                && self.settings.notification_sounds.volume_percent > 0
                && self.ensure_audio_output().is_ok()
                && let Some(audio) = &self.audio
            {
                audio.ringtone(self.settings.notification_sounds.volume_percent);
            }
            self.ring_tick = Instant::now();
        }
    }
    fn poll_events(&mut self) {
        self.poll_contacts();
        self.apply_audio_device_preferences();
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
                !self.talk_gate.permits_transmission(
                    self.settings.talk_shortcut,
                    self.settings.push_to_talk,
                    self.muted || self.deafened,
                    Instant::now(),
                    crate::talk_shortcut::is_key_down,
                ),
                Ordering::Relaxed,
            );
            audio.deafened.store(self.deafened, Ordering::Relaxed);
            audio.microphone_gain(self.settings.microphone_gain_percent);
            audio.set_voice_activation(self.effective_voice_activation());
            if audio.input_clipped.swap(false, Ordering::Relaxed) {
                self.last_microphone_clip = Some(Instant::now());
            }
            if audio.transmitting.load(Ordering::Relaxed)
                && f32::from_bits(audio.level.load(Ordering::Relaxed)) > 0.025
            {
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
                    let volume = self.settings.voice_volumes.get(&id).copied().unwrap_or(100);
                    if volume == 100 {
                        audio.receive(id, &packet);
                    } else {
                        audio.receive_with_volume(id, &packet, volume);
                    }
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
        while let Some(event) = self
            .handle
            .as_ref()
            .and_then(|network_handle| network_handle.events.try_recv().ok())
        {
            match event {
                Event::Ready { mut invite, own_id } => {
                    self.own_id = own_id;
                    if let Some(address) = &self.contact_address
                        && let Some(handle) = &self.handle
                    {
                        let _ = handle.commands.try_send(Command::Contact(address.clone()));
                    }
                    if let Some(name) = self.pending_room_name.take() {
                        invite.name = name;
                    }
                    self.room_name = invite.name.clone();
                    self.room_id = Some(invite.room_id());
                    self.draft = self.settings.drafts.text(&invite.room_id());
                    self.invite_output = invite.encode().unwrap_or_default();
                    self.settings.last_invite = self.invite_output.clone();
                    let room = SavedRoom {
                        name: self.room_name.clone(),
                        invite: self.invite_output.clone(),
                        id: invite.room_id(),
                    };
                    if let Some(saved) = self
                        .settings
                        .rooms
                        .iter_mut()
                        .find(|saved_room| saved_room.id == room.id)
                    {
                        *saved = room;
                    } else {
                        self.settings.rooms.push(room);
                    }
                    self.save_settings();
                    self.status.clear();
                    if self.join_voice_when_ready {
                        self.join_voice_when_ready = false;
                        if let Err(error) = self.join_voice_channel() {
                            self.status = error.to_string();
                        }
                    }
                    if let Some(friend) = self.pending_friend_call.take()
                        && let Err(error) = self.send_friend_invitation(&friend)
                    {
                        self.status = error.to_string();
                    }
                    if let Some(id) = &self.room_id {
                        match std::fs::read_to_string(self.paths.chats.join(format!("{id}.jsonl")))
                        {
                            Ok(text) => {
                                for line in text.lines() {
                                    if let Ok(message) = serde_json::from_str::<ChatMessage>(line)
                                        && self.seen.insert(message.id.clone())
                                    {
                                        if message.author != self.own_id
                                            && let Some(attachment) = &message.attachment
                                            && let Some(path) = crate::files::existing_download(
                                                &self.paths.files,
                                                attachment,
                                            )
                                        {
                                            self.downloaded.insert(attachment.id.clone(), path);
                                        }
                                        self.messages.push(message);
                                    }
                                }
                            }
                            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                            Err(_) => self.status = "Не удалось прочитать историю сообщений".into(),
                        }
                    }
                }
                Event::ConnectionStatus(status) => {
                    self.connection_status = status;
                }
                Event::Members(members) => {
                    let removed = self
                        .members
                        .iter()
                        .filter(|old| {
                            !members
                                .iter()
                                .any(|member| member.address.id == old.address.id)
                        })
                        .map(|member| member.address.id.to_string())
                        .collect::<Vec<_>>();
                    for id in removed {
                        self.connection_status.remove(&id);
                        let target = CallTarget::RoomPeer(id.clone());
                        self.clear_disconnected_incoming(&target);
                        if let Some(call) = self.outgoing_calls.entries.get(&target) {
                            let call_id = call.call_id.clone();
                            self.outgoing_calls.failed(&target, &call_id);
                        }
                        self.remove_view(&id);
                        if let Some(audio) = &self.audio {
                            audio.remove_peer(&id);
                        }
                    }
                    let ended = members
                        .iter()
                        .filter(|member| {
                            member.address.id.to_string() != self.own_id && !member.presence.sharing
                        })
                        .map(|member| member.address.id.to_string())
                        .filter(|id| self.players.contains_key(id))
                        .collect::<Vec<_>>();
                    for id in ended {
                        self.remove_view(&id);
                    }
                    if self.in_voice
                        && self.settings.notification_sounds.participant_activity
                        && self.settings.notification_sounds.volume_percent > 0
                        && let Some(sound) = crate::notification_sounds::voice_activity_sound(
                            &self.members,
                            &members,
                            &self.own_id,
                        )
                        && let Some(audio) = &self.audio
                    {
                        audio.participant_sound(
                            sound,
                            self.settings.notification_sounds.volume_percent,
                        );
                    }
                    for member in &members {
                        if member.presence.voice {
                            let peer = member.address.id.to_string();
                            self.outgoing_calls.answer(
                                &CallTarget::RoomPeer(peer.clone()),
                                None,
                                true,
                            );
                            for friend in &self.settings.friends {
                                if friend.room_peer == peer {
                                    self.outgoing_calls.answer(
                                        &CallTarget::Contact(friend.address.id.to_string()),
                                        None,
                                        true,
                                    );
                                }
                            }
                        }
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
                    self.file_verifications.remove(&id);
                    self.downloaded.insert(id, path);
                    self.status = "Файл скачан".into();
                }
                Event::DownloadStarted { id, progress } => {
                    self.downloads.insert(id, progress);
                }
                Event::FileVerified { id, result } => {
                    let status = match result {
                        Ok(()) => crate::file_transfer::VerificationStatus::Valid {
                            checked_at: network::timestamp(),
                        },
                        Err(error) => crate::file_transfer::VerificationStatus::Failed(error),
                    };
                    self.file_verifications.insert(id, status);
                }
                Event::FriendRequest { peer, profile } => {
                    if !self
                        .settings
                        .friends
                        .iter()
                        .any(|friend| friend.address.id == profile.address.id)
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
                Event::Ring {
                    peer,
                    name,
                    call_id,
                } => self.receive_call(CallTarget::RoomPeer(peer), name, None, call_id),
                Event::CallAnswered { peer, signal } => {
                    self.receive_call_answer(CallTarget::RoomPeer(peer), Some(signal), false)
                }
                Event::OutgoingRoomCall { call_id, targets } => {
                    if self.queued_room_call.as_ref() != Some(&call_id) {
                        for member in targets {
                            let _ = self.send_call_outcome(
                                &CallTarget::RoomPeer(member.address.id.to_string()),
                                Some(call_id.clone()),
                                CallOutcome::Cancelled,
                            );
                        }
                        continue;
                    }
                    self.queued_room_call = None;
                    for member in targets {
                        let target = CallTarget::RoomPeer(member.address.id.to_string());
                        self.outgoing_calls.start(
                            target.clone(),
                            member.name,
                            call_id.clone(),
                            Instant::now(),
                            Some(member.structured_calls),
                        );
                        self.outgoing_calls
                            .delivered(&target, &call_id, member.structured_calls);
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
    fn apply_actions(&mut self, context: &egui::Context) {
        for action in std::mem::take(&mut self.actions) {
            let result = (|| -> anyhow::Result<()> {
                match action {
                    Action::ExportDiagnostics => {
                        let activation = self.effective_voice_activation();
                        let report = crate::diagnostics::DiagnosticReport::new(
                            crate::diagnostics::SessionSnapshot {
                                room_connected: self.room_id.is_some(),
                                saved_rooms_count: self.settings.rooms.len(),
                                saved_friends_count: self.settings.friends.len(),
                                online_friends_count: self
                                    .friend_online
                                    .values()
                                    .filter(|online| **online)
                                    .count(),
                                room_members_count: self.members.len(),
                                voice_members_count: self
                                    .members
                                    .iter()
                                    .filter(|member| member.presence.voice)
                                    .count(),
                                loaded_messages_count: self.messages.len(),
                                active_downloads_count: self
                                    .downloads
                                    .values()
                                    .filter(|progress| progress.snapshot().phase.active())
                                    .count(),
                                video_players_count: self.players.len(),
                            },
                            crate::diagnostics::AudioSnapshot {
                                voice_connected: self.in_voice,
                                microphone_muted: self.muted,
                                output_muted: self.deafened,
                                input_gain_percent: self.settings.microphone_gain_percent,
                                custom_input_device: !self.settings.input_device.is_empty(),
                                custom_output_device: !self.settings.output_device.is_empty(),
                                push_to_talk: self.settings.push_to_talk,
                                voice_activation_effective: activation.enabled,
                                activation_threshold_decibels: activation.threshold_decibels,
                                activation_release_milliseconds: activation.release_milliseconds,
                                local_microphone_check_active: self.microphone_check.is_some(),
                            },
                            crate::diagnostics::ScreenSnapshot {
                                sharing: self.sharing.is_some(),
                                system_audio_active: self.desktop_audio.is_some(),
                                configured_frames_per_second: self
                                    .settings
                                    .screen_frames_per_second,
                                configured_megabits_per_second: self
                                    .settings
                                    .screen_megabits_per_second,
                            },
                        );
                        self.diagnostic_report = Some(report.save(&self.paths.settings)?);
                        self.status = "Диагностика сохранена".into();
                    }
                    Action::Create => {
                        let name = self
                            .new_room_name
                            .trim()
                            .chars()
                            .take(60)
                            .collect::<String>();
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
                    Action::JoinVoice => self.join_voice_channel()?,
                    Action::EndCall => self.end_call(),
                    Action::ToggleMute => {
                        self.microphone_check.take();
                        self.muted = !self.muted;
                    }
                    Action::ToggleDeafen => {
                        self.microphone_check.take();
                        self.deafened = !self.deafened;
                    }
                    Action::ShowShare => {
                        let (sender, receiver) = std::sync::mpsc::channel();
                        self.source_loading = Some(receiver);
                        self.sources.clear();
                        std::thread::spawn(move || {
                            let _ = sender.send(crate::screen::sources().map_err(|error| {
                                format!("Не удалось получить список экранов и окон: {error}")
                            }));
                        });
                        self.selected_source = 0;
                        self.share_dialog = true;
                    }
                    Action::StartShare => self.start_share()?,
                    Action::StopShare => self.stop_share(),
                    Action::Watch(id) => self.watch_stream(id)?,
                    Action::StopWatch(id) => self.remove_view(&id),
                    Action::StreamMute(id) => {
                        let state = self.settings.stream_volumes.entry(id.clone()).or_default();
                        state.muted = !state.muted;
                        self.apply_stream_volume(&id);
                    }
                    Action::StreamVolume(id) => self.apply_stream_volume(&id),
                    Action::VoiceVolume(id) => {
                        let volume = self.settings.voice_volumes.get(&id).copied().unwrap_or(100);
                        if let Some(audio) = &self.audio {
                            audio.voice_volume(&id, volume);
                        }
                        self.settings_changed_at = Some(Instant::now());
                    }
                    Action::ToggleFavorite(id) => {
                        if !self.settings.favorite_friends.remove(&id) {
                            self.settings.favorite_friends.insert(id);
                        }
                        self.settings_changed_at = Some(Instant::now());
                    }
                    Action::ToggleFavoriteRoom(id) => {
                        if !self.settings.favorite_rooms.remove(&id) {
                            self.settings.favorite_rooms.insert(id);
                        }
                        self.settings_changed_at = Some(Instant::now());
                    }
                    Action::Focus(id) => {
                        if self.focus.as_deref() == Some(&id) {
                            self.focus = None;
                        } else {
                            self.focus = Some(id);
                        }
                    }
                    Action::JumpToMessage {
                        room_id,
                        message_id,
                    } => {
                        if self.room_id.as_ref() == Some(&room_id) {
                            if self.fullscreen {
                                self.fullscreen = false;
                                context.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
                            }
                            self.friends_page = false;
                            self.voice_page = false;
                            self.message_scroll_target = Some(message_id.clone());
                            self.message_highlight = Some((message_id, Instant::now()));
                        }
                    }
                    Action::ToggleFull => {
                        self.fullscreen = !self.fullscreen;
                        self.fullscreen_controls.reveal(Instant::now());
                        context
                            .send_viewport_cmd(egui::ViewportCommand::Fullscreen(self.fullscreen));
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
                    Action::ReplyTo(reference) => {
                        if self.room_id.is_some() && self.handle.is_some() {
                            if reference.is_valid() {
                                self.reply_to = Some(reference);
                                context.memory_mut(|memory| {
                                    memory.request_focus(egui::Id::new(
                                        interface_components::CHAT_COMPOSER_ID,
                                    ));
                                });
                            } else {
                                self.status = "Не удалось выбрать исходное сообщение".into();
                            }
                        }
                    }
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
                        if self.queued_room_call.is_none()
                            && !self.outgoing_calls.entries.iter().any(|(target, call)| {
                                matches!(target, CallTarget::RoomPeer(_)) && call.phase.active()
                            })
                        {
                            self.join_voice_channel()?;
                            if let Some(handle) = &self.handle {
                                let call_id = network::random_id();
                                handle.commands.try_send(Command::Ring {
                                    call_id: call_id.clone(),
                                })?;
                                self.queued_room_call = Some(call_id);
                            }
                        }
                    }
                    Action::CallFriend(id) => self.call_friend(id)?,
                    Action::CancelInvitation(target) => {
                        if let Some(signal) = self.outgoing_calls.cancel(&target) {
                            let _ = self.send_call_outcome(
                                &target,
                                Some(signal.call_id),
                                signal.outcome,
                            );
                        }
                        if let CallTarget::Contact(id) = &target
                            && self.pending_friend_call.as_ref() == Some(id)
                        {
                            self.pending_friend_call = None;
                            self.join_voice_when_ready = false;
                        }
                    }
                    Action::DismissInvitation(target) => {
                        if !self.outgoing_calls.active(&target) {
                            self.outgoing_calls.entries.remove(&target);
                        }
                    }
                    Action::AcceptCall => self.answer_call(CallOutcome::Accepted)?,
                    Action::DeclineCall => self.answer_call(CallOutcome::Declined)?,
                }
                Ok(())
            })();
            if let Err(error) = result {
                self.status = error.to_string();
            }
        }
    }
    fn draw_room_rail(&mut self, interface: &mut egui::Ui) {
        egui::Panel::left("rail")
            .exact_size(64.0)
            .frame(egui::Frame::new().fill(RAIL_COLOR).inner_margin(8))
            .show(interface, |interface| {
                interface.add_space(4.0);
                if interface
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
                interface.add_space(8.0);
                interface.separator();
                let rooms = crate::room_views::visible_rooms(
                    self.settings.rooms.iter().enumerate().map(|(index, room)| {
                        crate::room_views::RoomSummary {
                            index,
                            id: &room.id,
                            name: &room.name,
                        }
                    }),
                    &self.settings.favorite_rooms,
                    "",
                    crate::room_views::RoomFilter::All,
                );
                for room in rooms {
                    let active = self.room_id.as_deref() == Some(room.id);
                    let (rect, response) =
                        interface.allocate_exact_size(Vec2::splat(46.0), egui::Sense::click());
                    interface.painter().rect_filled(
                        rect,
                        12.0,
                        if active { ACCENT } else { SURFACE },
                    );
                    interface.painter().text(
                        rect.center(),
                        egui::Align2::CENTER_CENTER,
                        room.name
                            .chars()
                            .next()
                            .unwrap_or('К')
                            .to_uppercase()
                            .to_string(),
                        egui::FontId::proportional(19.0),
                        if active { SIDEBAR_COLOR } else { TEXT },
                    );
                    let favorite = self.settings.favorite_rooms.contains(room.id);
                    if favorite {
                        interface.painter().text(
                            rect.right_bottom() - egui::vec2(8.0, 8.0),
                            egui::Align2::CENTER_CENTER,
                            "★",
                            egui::FontId::proportional(12.0),
                            TEXT,
                        );
                    }
                    response.context_menu(|interface| {
                        if interface
                            .button(if favorite {
                                "Убрать из избранного"
                            } else {
                                "В избранное"
                            })
                            .clicked()
                        {
                            self.actions
                                .push(Action::ToggleFavoriteRoom(room.id.into()));
                            interface.close();
                        }
                    });
                    if response.on_hover_text(room.name).clicked() && !active {
                        self.actions.push(Action::SelectRoom(room.index));
                    }
                }
                interface.add_space(8.0);
                if interface_components::icon_button(
                    interface,
                    Icon::Plus,
                    false,
                    "Создать комнату или присоединиться",
                )
                .clicked()
                {
                    self.room_dialog = true;
                }
            });
    }
    fn resize_sidebar(
        &mut self,
        interface: &mut egui::Ui,
        rectangle: egui::Rect,
        maximum: f32,
        channels: bool,
    ) {
        let edge = if channels {
            rectangle.right()
        } else {
            rectangle.left()
        };
        let handle = egui::Rect::from_min_max(
            egui::pos2(edge - 4.0, rectangle.top()),
            egui::pos2(edge + 4.0, rectangle.bottom()),
        );
        let response = interface
            .interact(
                handle,
                egui::Id::new(if channels {
                    "resize_channels"
                } else {
                    "resize_members"
                }),
                egui::Sense::click_and_drag(),
            )
            .on_hover_cursor(egui::CursorIcon::ResizeHorizontal)
            .on_hover_text("Потяни для изменения ширины. Двойной щелчок — стандартная ширина.");
        if response.hovered() || response.dragged() {
            interface
                .painter()
                .vline(edge, rectangle.y_range(), egui::Stroke::new(1.0, ACCENT));
        }
        let press_origin = interface.input(|input| input.pointer.press_origin());
        if interface.input(|input| input.pointer.primary_pressed())
            && let Some(origin) = press_origin
            && handle.contains(origin)
            && interface.ctx().layer_id_at(origin) == Some(interface.layer_id())
        {
            // Input may contain press and motion in the same frame. Use the
            // press position rather than requiring a prior hover at the edge.
            if interface.input(|input| input.pointer.primary_down()) {
                interface.ctx().set_dragged_id(response.id);
            }
        }
        let saved = if channels {
            &mut self.settings.panel_widths.channels
        } else {
            &mut self.settings.panel_widths.members
        };
        if response.double_clicked() {
            *saved = if channels { 250.0 } else { 205.0 };
            self.settings_changed_at = Some(Instant::now());
        } else if (interface.ctx().is_being_dragged(response.id) || response.drag_stopped())
            && let Some(pointer) = interface.input(|input| input.pointer.interact_pos())
        {
            let minimum = if channels { 190.0 } else { 160.0 };
            let width = if channels {
                pointer.x - rectangle.left()
            } else {
                rectangle.right() - pointer.x
            }
            .clamp(minimum, maximum);
            if (*saved - width).abs() > 0.5 {
                *saved = width;
                self.settings_changed_at = Some(Instant::now());
            }
        }
    }
    fn draw_channel_sidebar(
        &mut self,
        interface: &mut egui::Ui,
        show_members: bool,
    ) -> (egui::Rect, f32) {
        let maximum = self
            .settings
            .panel_widths
            .channel_maximum(interface.available_width(), show_members);
        let panel = egui::Panel::left("channels")
            .exact_size(self.settings.panel_widths.channels.min(maximum))
            .resizable(false)
            .frame(egui::Frame::new().fill(SIDEBAR_COLOR).inner_margin(11))
            .show(interface, |interface| {
                self.draw_sidebar_header(interface);
                egui::Panel::bottom("profile")
                    .frame(
                        egui::Frame::new()
                            .fill(SURFACE)
                            .corner_radius(12)
                            .inner_margin(9),
                    )
                    .show(interface, |interface| self.draw_profile_dock(interface));
                egui::ScrollArea::vertical()
                    .id_salt("room_navigation")
                    .show(interface, |interface| {
                        interface.spacing_mut().item_spacing.y = 3.0;
                        if interface_components::navigation_row(
                            interface,
                            "Друзья",
                            Some(Icon::People),
                            self.friends_page,
                        )
                        .clicked()
                        {
                            self.friends_page = true;
                            self.voice_page = false;
                        }
                        if self.handle.is_some() {
                            interface.add_space(16.0);
                            interface
                                .label(RichText::new("Каналы").color(MUTED).size(12.0).strong());
                            let chat_selected = !self.voice_page && !self.friends_page;
                            if interface_components::navigation_row(
                                interface,
                                "#   Общий",
                                None,
                                chat_selected,
                            )
                            .clicked()
                            {
                                self.voice_page = false;
                                self.friends_page = false;
                            }
                            if interface_components::navigation_row(
                                interface,
                                "Голосовая",
                                Some(Icon::Sound),
                                self.voice_page && !self.friends_page,
                            )
                            .clicked()
                            {
                                self.voice_page = true;
                                self.friends_page = false;
                                if !self.in_voice {
                                    self.actions.push(Action::JoinVoice);
                                }
                            }
                            for member in self.members.iter().filter(|member| member.presence.voice)
                            {
                                interface.horizontal(|interface| {
                                    interface.add_space(31.0);
                                    interface_components::avatar(
                                        interface,
                                        &member.name,
                                        &member.address.id.to_string(),
                                        21.0,
                                        member.presence.speaking,
                                    );
                                    let color = if member.presence.muted { MUTED } else { TEXT };
                                    interface
                                        .add(
                                            egui::Label::new(
                                                RichText::new(&member.name).color(color),
                                            )
                                            .truncate(),
                                        )
                                        .on_hover_text(&member.name);
                                });
                            }
                        }
                    });
            });
        (panel.response.rect, maximum)
    }

    fn draw_sidebar_header(&mut self, interface: &mut egui::Ui) {
        let title = if self.room_name.is_empty() {
            "Campfire"
        } else {
            &self.room_name
        };
        let menu = interface
            .horizontal(|interface| {
                interface
                    .add_sized(
                        egui::vec2((interface.available_width() - 42.0).max(70.0), 38.0),
                        egui::Label::new(RichText::new(title).strong().size(17.0)).truncate(),
                    )
                    .on_hover_text(title);
                interface_components::toolbar_icon(interface, Icon::More, false, false, "Комнаты")
            })
            .inner;
        egui::Popup::menu(&menu)
            .width(236.0)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .show(|interface| {
                interface.label(RichText::new("Комнаты").strong());
                interface.horizontal(|interface| {
                    for (filter, label) in [
                        (crate::room_views::RoomFilter::All, "Все"),
                        (crate::room_views::RoomFilter::Favorites, "Избранные"),
                    ] {
                        if interface
                            .selectable_value(&mut self.settings.room_filter, filter, label)
                            .changed()
                        {
                            self.settings_changed_at = Some(Instant::now());
                        }
                    }
                });
                interface.add(
                    egui::TextEdit::singleline(&mut self.search)
                        .hint_text("Найти комнату")
                        .desired_width(f32::INFINITY),
                );
                let rooms = crate::room_views::visible_rooms(
                    self.settings.rooms.iter().enumerate().map(|(index, room)| {
                        crate::room_views::RoomSummary {
                            index,
                            id: &room.id,
                            name: &room.name,
                        }
                    }),
                    &self.settings.favorite_rooms,
                    &self.search,
                    self.settings.room_filter,
                );
                egui::ScrollArea::vertical()
                    .max_height(245.0)
                    .show(interface, |interface| {
                        if rooms.is_empty() {
                            interface.small("Комнаты не найдены");
                        }
                        for room in rooms {
                            interface.horizontal(|interface| {
                                let favorite = self.settings.favorite_rooms.contains(room.id);
                                if interface
                                    .small_button(if favorite { "★" } else { "☆" })
                                    .on_hover_text(if favorite {
                                        "Убрать из избранного"
                                    } else {
                                        "В избранное"
                                    })
                                    .clicked()
                                {
                                    self.actions
                                        .push(Action::ToggleFavoriteRoom(room.id.into()));
                                }
                                if interface_components::navigation_row(
                                    interface,
                                    room.name,
                                    Some(Icon::Chat),
                                    self.room_id.as_deref() == Some(room.id),
                                )
                                .clicked()
                                {
                                    self.actions.push(Action::SelectRoom(room.index));
                                    self.search.clear();
                                    interface.close();
                                }
                            });
                        }
                    });
                if interface_components::navigation_row(
                    interface,
                    "Добавить комнату",
                    Some(Icon::Plus),
                    false,
                )
                .clicked()
                {
                    self.room_dialog = true;
                    self.room_entry = RoomEntry::Create;
                    interface.close();
                }
                if self.handle.is_some()
                    && interface
                        .button(RichText::new("Выйти из комнаты").color(RED))
                        .clicked()
                {
                    self.actions.push(Action::LeaveRoom);
                    interface.close();
                }
            });
        interface.add_space(9.0);
    }

    fn draw_profile_dock(&mut self, interface: &mut egui::Ui) {
        if self.in_voice || self.sharing.is_some() || !self.players.is_empty() {
            interface.horizontal(|interface| {
                interface.colored_label(
                    GREEN,
                    if self.in_voice {
                        "Голос подключён"
                    } else {
                        "Трансляция"
                    },
                );
                interface.with_layout(
                    egui::Layout::right_to_left(egui::Align::Center),
                    |interface| {
                        if interface_components::icon_button(
                            interface,
                            Icon::Hangup,
                            true,
                            "Выйти из звонка",
                        )
                        .clicked()
                        {
                            self.actions.push(Action::EndCall);
                        }
                        if interface_components::icon_button(
                            interface,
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
                    },
                );
            });
            interface.add_space(3.0);
        }
        interface.horizontal(|interface| {
            interface_components::avatar(
                interface,
                &self.settings.name,
                &self.own_id,
                32.0,
                self.last_presence.speaking,
            );
            interface.vertical(|interface| {
                interface.spacing_mut().item_spacing.y = 1.0;
                if crate::profile_card::name_button(interface, &self.settings.name) {
                    self.profile_card = Some(crate::profile_card::ProfileCard::new(
                        self.settings.name.clone(),
                        self.own_id.parse().ok(),
                        self.contact_address.as_ref().map(|address| address.id),
                    ));
                }
                let presence = if self.in_voice {
                    "В голосовой"
                } else if self.handle.is_some() {
                    "В сети"
                } else {
                    "Не в комнате"
                };
                interface.label(RichText::new(presence).size(12.0).color(MUTED));
            });
        });
        interface.horizontal(|interface| {
            if interface_components::icon_button(
                interface,
                Icon::Microphone,
                self.muted,
                "Микрофон",
            )
            .clicked()
            {
                self.actions.push(Action::ToggleMute);
            }
            if interface_components::icon_button(interface, Icon::Sound, self.deafened, "Звук")
                .clicked()
            {
                self.actions.push(Action::ToggleDeafen);
            }
            if interface_components::toolbar_icon(
                interface,
                Icon::Settings,
                self.settings_dialog,
                false,
                "Настройки",
            )
            .clicked()
            {
                self.settings_dialog = true;
            }
        });
    }

    fn member_list(&mut self, interface: &mut egui::Ui) -> (egui::Rect, f32) {
        let maximum = crate::panel_widths::PanelWidths::member_maximum(interface.available_width());
        let panel = egui::Panel::right("members")
            .exact_size(self.settings.panel_widths.members.min(maximum))
            .resizable(false)
            .frame(egui::Frame::new().fill(SIDEBAR_COLOR).inner_margin(12))
            .show(interface, |interface| {
                interface.add_space(15.0);
                interface.label(
                    RichText::new(format!("Участники · {}", self.members.len()))
                        .size(13.0)
                        .color(MUTED),
                );
                interface.add_space(12.0);
                egui::ScrollArea::vertical().show(interface, |interface| {
                    for member in &self.members {
                        let id = member.address.id.to_string();
                        let member_row = interface.horizontal(|interface| {
                            interface_components::avatar(
                                interface,
                                &member.name,
                                &id,
                                32.0,
                                member.presence.speaking,
                            );
                            interface.vertical(|interface| {
                                if crate::profile_card::name_button(interface, &member.name) {
                                    let contact_identity = self
                                        .contact_address
                                        .as_ref()
                                        .filter(|_| id == self.own_id)
                                        .map(|address| address.id);
                                    self.profile_card =
                                        Some(crate::profile_card::ProfileCard::new(
                                            member.name.clone(),
                                            Some(member.address.id),
                                            contact_identity,
                                        ));
                                }
                                let status = if member.presence.sharing {
                                    "Демонстрирует экран"
                                } else if member.presence.muted {
                                    "Микрофон выключен"
                                } else if member.presence.voice {
                                    "В голосовой комнате"
                                } else {
                                    "В сети"
                                };
                                interface.label(RichText::new(status).size(10.0).color(
                                    if member.presence.sharing {
                                        GREEN
                                    } else {
                                        MUTED
                                    },
                                ));
                                if id != self.own_id {
                                    crate::connection_status::show(
                                        interface,
                                        self.connection_status.get(&id).copied(),
                                    );
                                    if self
                                        .settings
                                        .friends
                                        .iter()
                                        .any(|friend| friend.room_peer == id)
                                    {
                                        interface
                                            .label(RichText::new("Друг").size(10.0).color(GREEN));
                                    } else if self.pending_friends.contains_key(&id) {
                                        interface.small("Запрос отправлен");
                                    } else if interface
                                        .add_enabled(
                                            member.contact.is_some()
                                                && self.contact_address.is_some(),
                                            egui::Button::new("В друзья").small(),
                                        )
                                        .clicked()
                                    {
                                        self.actions.push(Action::AddFriend(id.clone()));
                                    }
                                }
                            });
                        });
                        if id != self.own_id {
                            member_row.response.context_menu(|interface| {
                                if voice_volume_controls(
                                    interface,
                                    &mut self.settings.voice_volumes,
                                    &id,
                                ) {
                                    self.actions.push(Action::VoiceVolume(id.clone()));
                                }
                            });
                        }
                        interface.add_space(9.0);
                    }
                });
            });
        (panel.response.rect, maximum)
    }
    fn call_controls(&mut self, interface: &mut egui::Ui) {
        interface.horizontal(|interface| {
            interface.add_space(((interface.available_width() - 400.0) * 0.5).max(0.0));
            if interface_components::icon_button(
                interface,
                Icon::Microphone,
                self.muted,
                "Включить / выключить микрофон",
            )
            .clicked()
            {
                self.actions.push(Action::ToggleMute);
            }
            if interface_components::icon_button(
                interface,
                Icon::Sound,
                self.deafened,
                "Включить / выключить весь звук",
            )
            .clicked()
            {
                self.actions.push(Action::ToggleDeafen);
            }
            if interface_components::icon_button(
                interface,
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
            if interface_components::icon_button(
                interface,
                Icon::Hangup,
                true,
                "Отключиться от звонка",
            )
            .clicked()
            {
                self.actions.push(Action::EndCall);
            }
            interface.separator();
            interface.checkbox(&mut self.settings.only_streams, "Только трансляции");
            if interface_components::icon_button(
                interface,
                Icon::Fullscreen,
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
            if self.focus.is_some() && interface.button("Показать все").clicked() {
                self.focus = None;
            }
        });
    }
    fn draw_call_stage(&mut self, interface: &mut egui::Ui, size: Vec2) {
        let members = self.members.clone();
        let mut tiles = vec![];
        for member in &members {
            if member.presence.sharing
                || member.address.id.to_string() == self.own_id && self.sharing.is_some()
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
                |tile| matches!(tile,Tile::Stream(member)if member.address.id.to_string()==*focus),
            );
        }
        let count = tiles.len();
        let size = egui::vec2(size.x.max(1.0), size.y.max(1.0));
        let (rect, _) = interface.allocate_exact_size(size, egui::Sense::hover());
        interface
            .painter()
            .rect_filled(rect, 0.0, Color32::from_rgb(5, 5, 7));
        if tiles.is_empty() {
            interface.scope_builder(
                egui::UiBuilder::new()
                    .max_rect(rect.shrink(20.0))
                    .layout(egui::Layout::top_down(egui::Align::Center)),
                |interface| {
                    interface.add_space((size.y * 0.27).max(8.0));
                    interface.label(
                        RichText::new(if self.settings.only_streams {
                            "Сейчас нет трансляций"
                        } else {
                            "Голосовая комната"
                        })
                        .size(21.0),
                    );
                    if !self.in_voice
                        && self.handle.is_some()
                        && interface.button("Подключиться к голосовой").clicked()
                    {
                        self.actions.push(Action::JoinVoice);
                    }
                    interface.label(
                        RichText::new("Можно общаться, играть и показывать экран друзьям")
                            .color(MUTED),
                    );
                },
            );
            interface.advance_cursor_after_rect(rect);
            return;
        }
        let gap = 8.0;
        let mut best = (1usize, 0.0f32, 0.0f32);
        for column_count in 1..=count {
            let rows = count.div_ceil(column_count);
            let tile_width = ((size.x - gap * (column_count - 1) as f32) / column_count as f32)
                .min((size.y - gap * (rows - 1) as f32) / rows as f32 * 16.0 / 9.0);
            if tile_width > best.1 {
                best = (column_count, tile_width, tile_width * 9.0 / 16.0);
            }
        }
        let (column_count, tile_width, tile_height) = best;
        let rows = count.div_ceil(column_count);
        let top =
            rect.top() + (size.y - (tile_height * rows as f32 + gap * (rows - 1) as f32)) * 0.5;
        for (index, tile) in tiles.into_iter().enumerate() {
            let row = index / column_count;
            let column_index = index % column_count;
            let total = (count - row * column_count).min(column_count);
            let x = rect.left()
                + (size.x - (tile_width * total as f32 + gap * total.saturating_sub(1) as f32))
                    * 0.5
                + column_index as f32 * (tile_width + gap);
            self.draw_call_tile(
                interface,
                tile,
                egui::Rect::from_min_size(
                    egui::pos2(x, top + row as f32 * (tile_height + gap)),
                    egui::vec2(tile_width, tile_height),
                ),
            );
        }
        interface.advance_cursor_after_rect(rect);
    }
    fn draw_call_tile(&mut self, interface: &mut egui::Ui, tile: Tile, rect: egui::Rect) {
        let (is_stream, member) = match tile {
            Tile::Stream(member) => (true, member),
            Tile::Person(member) => (false, member),
        };
        let id = member.address.id.to_string();
        let own = id == self.own_id;
        let response = interface.interact(
            rect,
            egui::Id::new(("calltile", &id, is_stream)),
            egui::Sense::click(),
        );
        if !is_stream && !own {
            response.context_menu(|interface| {
                if voice_volume_controls(interface, &mut self.settings.voice_volumes, &id) {
                    self.actions.push(Action::VoiceVolume(id.clone()));
                }
            });
        }
        interface
            .painter()
            .rect_filled(rect, 7.0, Color32::from_rgb(37, 39, 46));
        if is_stream && let Some(frame) = self.frames.get(&id) {
            let native = egui::vec2(frame.pixels.width() as f32, frame.pixels.height() as f32);
            let scale = (rect.width() / native.x).min(rect.height() / native.y);
            let area = egui::Rect::from_center_size(rect.center(), native * scale);
            interface.scope_builder(egui::UiBuilder::new().max_rect(area), |interface| {
                if let Some(renderer) = self.renderers.get(&id) {
                    renderer.show(interface, frame.clone(), area.size());
                }
            });
        } else {
            interface_components::avatar_at(
                interface.painter(),
                rect.center(),
                &member.name,
                &id,
                (rect.height() * 0.3).clamp(32.0, 90.0),
                member.presence.speaking,
            );
        }
        if member.presence.speaking && !is_stream {
            interface.painter().rect_stroke(
                rect,
                7.0,
                Stroke::new(2.0, GREEN),
                egui::StrokeKind::Inside,
            );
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
        interface_components::badge(
            interface.painter(),
            label,
            &name,
            Color32::from_black_alpha(170),
        );
        if is_stream {
            interface_components::badge(
                interface.painter(),
                egui::Rect::from_min_size(
                    rect.right_top() + egui::vec2(-78.0, 8.0),
                    egui::vec2(70.0, 18.0),
                ),
                "В ЭФИРЕ",
                RED,
            );
            let statistics = if own {
                self.sharing.as_ref().map(|sharing| &sharing.stats)
            } else {
                self.players.get(&id).map(|player| &player.stats)
            };
            if let Some(statistics) = statistics {
                let area = egui::Rect::from_min_size(
                    rect.left_top() + egui::vec2(8.0, 8.0),
                    egui::vec2(
                        (rect.width() - 100.0).max(1.0),
                        if own { 22.0 } else { 38.0 },
                    ),
                );
                let painter = interface.painter().with_clip_rect(area);
                painter.rect_filled(area, 4.0, Color32::from_black_alpha(170));
                painter.text(
                    area.left_top() + egui::vec2(4.0, 3.0),
                    egui::Align2::LEFT_TOP,
                    if own {
                        statistics.label()
                    } else {
                        statistics.viewer_label()
                    },
                    egui::FontId::proportional(10.0),
                    TEXT,
                );
                interface
                    .interact(
                        area,
                        egui::Id::new(("stream_statistics", &id)),
                        egui::Sense::hover(),
                    )
                    .on_hover_ui(|interface| {
                        interface.label(statistics.details(own));
                    });
            }
            if !self.players.contains_key(&id) {
                interface.scope_builder(
                    egui::UiBuilder::new()
                        .max_rect(egui::Rect::from_center_size(
                            rect.center() + egui::vec2(0.0, 45.0),
                            egui::vec2(150.0, 28.0),
                        ))
                        .layout(egui::Layout::top_down(egui::Align::Center)),
                    |interface| {
                        if interface.button("Смотреть трансляцию").clicked() {
                            self.actions.push(Action::Watch(id.clone()));
                        }
                    },
                );
            } else if !self.frames.contains_key(&id) {
                interface.painter().text(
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
                    .is_some_and(|volume_settings| volume_settings.muted);
                interface.scope_builder(
                    egui::UiBuilder::new().max_rect(egui::Rect::from_min_size(
                        rect.right_bottom() + egui::vec2(-44.0, -42.0),
                        Vec2::splat(34.0),
                    )),
                    |interface| {
                        let button = interface_components::icon_button(
                            interface,
                            Icon::Sound,
                            muted,
                            "Звук трансляции · правая кнопка для громкости",
                        );
                        if button.clicked() {
                            self.actions.push(Action::StreamMute(id.clone()));
                        }
                        button.context_menu(|interface| {
                            let volume =
                                self.settings.stream_volumes.entry(id.clone()).or_default();
                            if interface.checkbox(&mut volume.muted, "Без звука").changed()
                                || interface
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
            response.context_menu(|interface| {
                if interface.button("Увеличить трансляцию").clicked() {
                    self.actions.push(Action::Focus(id.clone()));
                    interface.close();
                }
                if !own
                    && self.players.contains_key(&id)
                    && interface.button("Прекратить просмотр").clicked()
                {
                    self.actions.push(Action::StopWatch(id.clone()));
                    interface.close();
                }
            });
        }
    }
    fn draw_chat(&mut self, interface: &mut egui::Ui) {
        egui::Panel::bottom("composer")
            .frame(egui::Frame::new().fill(BACKGROUND_COLOR).inner_margin(9))
            .show(interface, |interface| {
                let room_ready = self.room_id.is_some();
                egui::Frame::new()
                    .fill(interface_components::CONTROL_SURFACE)
                    .corner_radius(13)
                    .inner_margin(6)
                    .show(interface, |interface| {
                        if let Some(reference) = &self.reply_to {
                            let original = self
                                .messages
                                .iter()
                                .find(|message| reference.points_to(&message.author, &message.id));
                            if crate::chat_replies::show_draft(interface, original) {
                                self.reply_to = None;
                            }
                        }
                        self.chat_media.show_selection(interface);
                        interface.horizontal(|interface| {
                            if interface
                                .add_enabled_ui(room_ready, |interface| {
                                    interface_components::toolbar_icon(
                                        interface,
                                        Icon::Plus,
                                        false,
                                        false,
                                        "Прикрепить файл",
                                    )
                                    .clicked()
                                })
                                .inner
                            {
                                self.actions.push(Action::Attach);
                            }
                            let tools_width = 3.0 * (34.0 + interface.spacing().item_spacing.x);
                            let editor_width =
                                (interface.available_width() - tools_width).max(80.0);
                            let response = interface
                                .add_enabled_ui(room_ready, |interface| {
                                    interface.add(interface_components::message_editor(
                                        &mut self.draft,
                                        editor_width,
                                    ))
                                })
                                .inner;
                            if response.changed() {
                                self.remember_draft();
                            }
                            let can_send = room_ready
                                && (!self.draft.trim().is_empty()
                                    || self.chat_media.selected().is_some());
                            if can_send
                                && response.has_focus()
                                && interface.input(|input| {
                                    input.key_pressed(egui::Key::Enter) && !input.modifiers.shift
                                })
                            {
                                self.actions.push(Action::Send);
                            }
                            if let Some(emoji) = interface
                                .add_enabled_ui(room_ready, |interface| {
                                    self.chat_media.show_toolbar(interface)
                                })
                                .inner
                            {
                                if self.draft.len() + emoji.len() <= network::MAX_CHAT_MESSAGE_BYTES
                                {
                                    self.draft.push_str(emoji);
                                    self.remember_draft();
                                }
                                response.request_focus();
                            }
                            if interface
                                .add_enabled_ui(can_send, |interface| {
                                    interface_components::toolbar_icon(
                                        interface,
                                        Icon::Send,
                                        false,
                                        true,
                                        "Отправить · Enter",
                                    )
                                    .clicked()
                                })
                                .inner
                            {
                                self.actions.push(Action::Send);
                                response.request_focus();
                            }
                        });
                    });
            });
        egui::ScrollArea::vertical()
            .stick_to_bottom(self.message_scroll_target.is_none())
            .auto_shrink([false, false])
            .show(interface, |interface| {
                let can_reply = self.room_id.is_some() && self.handle.is_some();
                if self.messages.is_empty() {
                    interface.add_space(25.0);
                    interface.heading("Добро пожаловать в #общий");
                    interface.label(
                        RichText::new(
                            "Начало вашей переписки. Здесь можно отправлять сообщения и файлы.",
                        )
                        .color(MUTED),
                    );
                    interface.add_space(20.0);
                }
                let mut originals = HashMap::new();
                if self.messages.iter().any(|message| message.reply_to.is_some()) {
                    originals.extend(self.messages.iter().map(|message| {
                        ((message.author.as_str(), message.id.as_str()), message)
                    }));
                }
                for message in &self.messages {
                    interface.add_space(self.settings.chat_density.message_gap());
                    let highlight = self.message_highlight.as_ref().is_some_and(|(id, time)| {
                        id == &message.id && time.elapsed() < Duration::from_secs(6)
                    });
                    let row = egui::Frame::new()
                        .fill(if highlight {
                            Color32::from_rgb(59, 48, 31)
                        } else {
                            Color32::TRANSPARENT
                        })
                        .inner_margin(self.settings.chat_density.message_margin())
                        .show(interface, |interface| {
                            if let Some(reference) = &message.reply_to {
                                let original = originals.get(&reference.key()).copied();
                                if crate::chat_replies::show_original(interface, original)
                                    && let (Some(room_id), Some(original)) = (&self.room_id, original)
                                {
                                    self.actions.push(Action::JumpToMessage {
                                        room_id: room_id.clone(),
                                        message_id: original.id.clone(),
                                    });
                                }
                            }
                            crate::chat_layout::show_message(
                                interface,
                                self.settings.chat_density,
                                message,
                                can_reply,
                                |interface| {
                                    if let Some(media) = &message.media {
                                        self.chat_media.show_message(interface, &message.id, media);
                                    }
                                    if let Some(file) = &message.attachment {
                                        egui::Frame::new()
                                            .fill(SURFACE)
                                            .corner_radius(10)
                                            .inner_margin(12)
                                            .show(interface, |interface| {
                                                interface
                                                    .label(RichText::new(&file.name).color(ACCENT));
                                                let size = if file.size < 1024 {
                                                    format!("{} Б", file.size)
                                                } else if file.size < 1_048_576 {
                                                    format!("{:.1} КБ", file.size as f64 / 1024.0)
                                                } else if file.size < 1_073_741_824 {
                                                    format!(
                                                        "{:.2} МБ",
                                                        file.size as f64 / 1_048_576.0
                                                    )
                                                } else {
                                                    format!(
                                                        "{:.2} ГБ",
                                                        file.size as f64 / 1_073_741_824.0
                                                    )
                                                };
                                                interface.label(
                                                    RichText::new(size).size(11.0).color(MUTED),
                                                );
                                                if let Some(path) = self.downloaded.get(&file.id) {
                                                    if interface
                                                        .small_button("Показать в папке")
                                                        .clicked()
                                                    {
                                                        self.actions
                                                            .push(Action::Reveal(path.clone()));
                                                    }
                                                    if crate::file_transfer::verification_button(interface, self.file_verifications.get(&file.id))
                                                        && let Some(handle) = &self.handle
                                                        && handle.commands.try_send(Command::VerifyFile(file.clone())).is_ok()
                                                    {
                                                        self.file_verifications.insert(file.id.clone(), crate::file_transfer::VerificationStatus::Checking);
                                                    }
                                                } else if message.author == self.own_id {
                                                    interface.small("Отправленный файл");
                                                } else if crate::file_transfer::download_button(
                                                    interface,
                                                    self.downloads.get(&file.id),
                                                ) && let Some(handle) = &self.handle
                                                {
                                                    let _ = handle.commands.try_send(
                                                        Command::Download {
                                                            peer: message.author.clone(),
                                                            attachment: file.clone(),
                                                        },
                                                    );
                                                }
                                            });
                                    }
                                },
                            )
                        });
                    if row.inner {
                        self.actions.push(Action::ReplyTo(
                            crate::chat_replies::ReplyReference::to_message(message),
                        ));
                    }
                    if self.message_scroll_target.as_ref() == Some(&message.id) {
                        row.response.scroll_to_me(Some(egui::Align::Center));
                        self.message_scroll_target = None;
                    }
                }
            });
    }
    fn draw_friend_list(&mut self, interface: &mut egui::Ui) {
        use crate::friend_views::{FriendFilter, visible_friends};
        let online_count = self
            .settings
            .friends
            .iter()
            .filter(|friend| self.friend_online.get(&friend.address.id.to_string()) == Some(&true))
            .count();
        egui::Frame::new().inner_margin(24).show(interface, |interface| {
            interface.horizontal_wrapped(|interface| {
                interface.heading("Друзья");
                if interface
                    .add(egui::Button::new("Пропущенные звонки").frame_when_inactive(false))
                    .clicked()
                {
                    self.missed_calls_dialog = true;
                }
            });
            interface.label(RichText::new(format!("В сети: {online_count} · Всего: {}", self.settings.friends.len())).color(MUTED));
            interface.add(egui::TextEdit::singleline(&mut self.friend_search)
                .hint_text("Найти друга").desired_width(320.0));
            let mut filter_changed = false;
            interface.horizontal_wrapped(|interface| {
                for (filter, label) in [(FriendFilter::All, "Все"), (FriendFilter::Online, "В сети"), (FriendFilter::Favorites, "Избранные")] {
                    filter_changed |= interface.selectable_value(&mut self.settings.friend_filter, filter, label).changed();
                }
            });
            if filter_changed { self.settings_changed_at = Some(Instant::now()); }
            interface.add_space(15.0);
            if self.settings.friends.is_empty() {
                interface.label("Пока нет добавленных друзей");
                let instructions = "Войди в общую комнату и нажми «В друзья» у участника. После принятия запроса друг останется здесь.";
                interface.label(RichText::new(instructions).color(MUTED));
                if interface.button("Войти в комнату").clicked() {
                    self.room_entry = RoomEntry::Join;
                    self.room_dialog = true;
                }
            }
            let friends = visible_friends(&self.settings.friends, &self.friend_online,
                &self.settings.favorite_friends, &self.friend_search, self.settings.friend_filter);
            if !self.settings.friends.is_empty() && friends.is_empty() {
                interface.label("Нет друзей, подходящих под поиск и выбранный фильтр");
            }
            egui::ScrollArea::vertical().show(interface, |interface| {
                for friend in friends {
                    let friend_id = friend.address.id.to_string();
                    let is_online = self.friend_online.get(&friend_id) == Some(&true);
                    let is_favorite = self.settings.favorite_friends.contains(&friend.address.id.to_string());
                    let status_text = if is_online { "В сети" } else { "Не в сети" };
                    let status_color = if is_online { GREEN } else { MUTED };
                    egui::Frame::new().inner_margin(12).show(interface, |interface| {
                        interface.horizontal(|interface| {
                            interface_components::avatar(interface, &friend.name, &friend_id, 42.0, false);
                            interface.vertical(|interface| {
                                if crate::profile_card::name_button(interface, &friend.name) {
                                    self.profile_card = Some(crate::profile_card::ProfileCard::new(
                                        friend.name.clone(),
                                        friend.room_peer.parse().ok(),
                                        Some(friend.address.id),
                                    ));
                                }
                                interface.label(RichText::new(status_text).color(status_color));
                            });
                            interface.with_layout(egui::Layout::right_to_left(egui::Align::Center), |interface| {
                                if interface.small_button(if is_favorite { "★" } else { "☆" })
                                    .on_hover_text(if is_favorite { "Убрать из избранного" } else { "В избранное" }).clicked() {
                                    self.actions.push(Action::ToggleFavorite(friend.address.id.to_string()));
                                }
                                interface.menu_button("Громкость", |interface| {
                                    if voice_volume_controls(interface, &mut self.settings.voice_volumes, &friend.room_peer) {
                                        self.actions.push(Action::VoiceVolume(friend.room_peer.clone()));
                                    }
                                });
                                if interface.add_enabled(is_online, egui::Button::new("Позвонить")).clicked() {
                                    self.actions.push(Action::CallFriend(friend_id.clone()));
                                }
                            });
                        });
                    });
                    interface.separator();
                }
            });
        });
    }
    fn outgoing_call_dialog(&mut self, context: &egui::Context) {
        if self.outgoing_calls.entries.is_empty() {
            return;
        }
        egui::Window::new("Приглашения в звонок")
            .default_width(290.0)
            .anchor(egui::Align2::RIGHT_TOP, [-18.0, 70.0])
            .resizable(false)
            .show(context, |interface| {
                egui::ScrollArea::vertical()
                    .max_height(280.0)
                    .show(interface, |interface| {
                        for (target, call) in &self.outgoing_calls.entries {
                            interface.label(RichText::new(&call.name).strong());
                            interface.label(RichText::new(call.phase.label()).color(
                                match call.phase {
                                    CallPhase::Accepted => GREEN,
                                    CallPhase::Unreachable => RED,
                                    _ => TEXT,
                                },
                            ));
                            if call.phase.active() {
                                if interface.small_button("Отменить приглашение").clicked()
                                {
                                    self.actions.push(Action::CancelInvitation(target.clone()));
                                }
                            } else if interface.small_button("Скрыть").clicked() {
                                self.actions.push(Action::DismissInvitation(target.clone()));
                            }
                            interface.separator();
                        }
                    });
            });
    }
    fn incoming_dialogs(&mut self, context: &egui::Context) {
        if let Some((_, profile)) = &self.friend_request {
            let name = profile.name.clone();
            let mut open = true;
            egui::Window::new("Запрос в друзья")
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .default_width(370.0)
                .show(context, |interface| {
                    interface.label(format!("{name} хочет добавить тебя в друзья"));
                    interface.add_space(12.0);
                    interface.horizontal(|interface| {
                        if interface.button("Принять").clicked() {
                            self.actions.push(Action::AcceptFriend);
                        }
                        if interface.button("Отклонить").clicked() {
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
                .map(|source_index| source_index.name.clone())
                .unwrap_or_else(|| self.room_name.clone());
            egui::Window::new("Входящий звонок")
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .default_width(380.0)
                .show(context, |interface| {
                    interface.vertical_centered(|interface| {
                        interface_components::avatar(interface, &name, &name, 72.0, false);
                        interface.heading(&name);
                        interface.label(format!("Зовёт в комнату «{room}»"));
                        interface.add_space(14.0);
                        interface.horizontal(|interface| {
                            if interface
                                .add(egui::Button::new("Принять").fill(GREEN))
                                .clicked()
                            {
                                self.actions.push(Action::AcceptCall);
                            }
                            if interface
                                .add(egui::Button::new("Отклонить").fill(RED))
                                .clicked()
                            {
                                self.actions.push(Action::DeclineCall);
                            }
                        });
                    });
                });
        }
    }
    fn main_content(&mut self, interface: &mut egui::Ui) {
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(BACKGROUND_COLOR).inner_margin(0))
            .show(interface, |interface| {
                egui::Panel::top("chat_header")
                    .exact_size(58.0)
                    .frame(egui::Frame::new().fill(SIDEBAR_COLOR).inner_margin(8))
                    .show(interface, |interface| {
                        interface.horizontal(|interface| {
                            interface_components::paint_icon(
                                interface.painter(),
                                interface.cursor().min + egui::vec2(13.0, 15.0),
                                Icon::Chat,
                                MUTED,
                            );
                            interface.add_space(32.0);
                            interface.vertical(|interface| {
                                interface.spacing_mut().item_spacing.y = 1.0;
                                let title = if self.friends_page {
                                    "Друзья"
                                } else if self.room_id.is_none() {
                                    "Главная"
                                } else {
                                    "# общий"
                                };
                                interface.label(RichText::new(title).strong().size(18.0));
                                if !self.friends_page && !self.room_name.is_empty() {
                                    interface
                                        .label(
                                            RichText::new(
                                                self.room_name.chars().take(20).collect::<String>(),
                                            )
                                            .color(MUTED)
                                            .size(12.0),
                                        )
                                        .on_hover_text(&self.room_name);
                                }
                            });
                            interface.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |interface| {
                                    if self.room_id.is_some()
                                        && !self.friends_page
                                        && interface_components::toolbar_icon(
                                            interface,
                                            Icon::People,
                                            self.settings.show_members,
                                            false,
                                            "Показать / скрыть участников",
                                        )
                                        .clicked()
                                    {
                                        self.settings.show_members = !self.settings.show_members;
                                    }
                                    if self.handle.is_some()
                                        && interface_components::toolbar_icon(
                                            interface,
                                            Icon::Invite,
                                            false,
                                            false,
                                            "Пригласить друга",
                                        )
                                        .clicked()
                                    {
                                        self.invite_dialog = true;
                                    }
                                    if self.room_id.is_some()
                                        && interface
                                            .add(interface_components::primary_button("Позвонить"))
                                            .clicked()
                                    {
                                        self.actions.push(Action::CallRoom);
                                    }
                                    if self.room_id.is_some()
                                        && interface_components::toolbar_icon(
                                            interface,
                                            Icon::Search,
                                            self.chat_search.is_open(),
                                            false,
                                            "Поиск в истории · Ctrl+F",
                                        )
                                        .clicked()
                                    {
                                        self.chat_search.open();
                                    }
                                },
                            );
                        });
                    });
                if !self.status.is_empty() {
                    egui::Frame::new()
                        .fill(Color32::from_rgb(67, 49, 35))
                        .inner_margin(8)
                        .show(interface, |interface| {
                            interface.horizontal(|interface| {
                                interface.label(&self.status);
                                if interface.small_button("Закрыть").clicked() {
                                    self.status.clear();
                                }
                            });
                        });
                }
                if self.friends_page {
                    self.draw_friend_list(interface);
                    return;
                }
                if self.handle.is_none() {
                    let offset = ((interface.available_height() - 200.0) * 0.44).max(16.0);
                    interface.add_space(offset);
                    interface.vertical_centered(|interface| {
                        interface.add(
                            egui::Image::new(&self.brand).fit_to_exact_size(Vec2::splat(48.0)),
                        );
                        interface.add_space(6.0);
                        interface.label(RichText::new("Собирайтесь у костра").strong().size(32.0));
                        interface.label(
                            RichText::new("Создайте комнату или войдите по приглашению.")
                                .color(MUTED),
                        );
                        interface.add_space(6.0);
                        if interface
                            .add(interface_components::primary_button("Добавить комнату"))
                            .clicked()
                        {
                            self.room_dialog = true;
                        }
                    });
                    return;
                }
                let call_active = self.voice_page
                    || self.in_voice
                    || self
                        .members
                        .iter()
                        .any(|member| member.presence.sharing || member.presence.voice);
                if call_active {
                    let height = (interface.available_height() * 0.52).clamp(190.0, 480.0);
                    egui::Panel::top("call_stage")
                        .exact_size(height + 49.0)
                        .frame(
                            egui::Frame::new()
                                .fill(Color32::from_rgb(5, 5, 7))
                                .inner_margin(8),
                        )
                        .resizable(true)
                        .show(interface, |interface| {
                            let space = egui::vec2(
                                interface.available_width(),
                                (interface.available_height() - 47.0).max(80.0),
                            );
                            self.draw_call_stage(interface, space);
                            interface.add_space(5.0);
                            self.call_controls(interface);
                        });
                }
                egui::Frame::new()
                    .inner_margin(10)
                    .show(interface, |interface| self.draw_chat(interface));
            });
    }
    fn draw_microphone_gain(&mut self, interface: &mut egui::Ui) {
        if settings_ui::row(interface, "Усиление", "", |interface, width| {
            interface.spacing_mut().slider_width = (width - 52.0).max(45.0);
            interface
                .add(
                    egui::Slider::new(&mut self.settings.microphone_gain_percent, 0..=200)
                        .suffix("%"),
                )
                .changed()
        }) {
            self.settings_changed_at = Some(Instant::now());
            if let Some(check) = &self.microphone_check {
                check.set_gain(self.settings.microphone_gain_percent);
            }
        }
        if self.in_voice
            && let Some(audio) = &self.audio
        {
            let level = f32::from_bits(audio.level.load(Ordering::Relaxed)).clamp(0.0, 1.0);
            interface.add(egui::ProgressBar::new(level).text("Уровень микрофона"));
        }
        if self
            .last_microphone_clip
            .is_some_and(|time| time.elapsed() < Duration::from_millis(700))
        {
            interface.colored_label(RED, "Перегрузка микрофона — уменьшите усиление");
        }
    }
    fn effective_voice_activation(&self) -> crate::voice_activation::VoiceActivation {
        let mut activation = self.settings.voice_activation;
        activation.enabled &= !self.settings.push_to_talk;
        activation
    }
    fn draw_microphone_check(&mut self, interface: &mut egui::Ui) {
        if let Some(check) = &self.microphone_check {
            check.set_voice_activation(self.effective_voice_activation());
        }
        let running = self.microphone_check.is_some();
        let hint = if self.in_voice {
            "Сначала выйдите из голосового канала."
        } else {
            "В наушниках вы услышите себя. Проверка длится до 30 секунд."
        };
        let clicked = settings_ui::row(
            interface,
            "Локальное прослушивание",
            hint,
            |interface, _| {
                interface
                    .add_enabled(
                        !self.in_voice,
                        egui::Button::new(if running {
                            "Остановить"
                        } else {
                            "Проверить"
                        })
                        .min_size(egui::vec2(108.0, 32.0)),
                    )
                    .clicked()
            },
        );
        if clicked {
            if running {
                self.microphone_check.take();
            } else {
                self.microphone_check = Some(crate::microphone_check::MicrophoneCheck::start(
                    &self.settings.input_device,
                    &self.settings.output_device,
                    self.settings.microphone_gain_percent,
                    self.effective_voice_activation(),
                ));
            }
        }
        if let Some(check) = &self.microphone_check {
            let text = if check.ready() {
                "Уровень микрофона"
            } else {
                "Подключаем устройство…"
            };
            interface.add(egui::ProgressBar::new(check.level()).text(text));
        }
    }
    fn draw_settings(&mut self, context: &egui::Context) {
        let (page, close) =
            settings_ui::show(context, self.settings_page, |interface, page| match page {
                SettingsPage::Profile => self.draw_profile_settings(interface),
                SettingsPage::Application => self.draw_application_settings(interface),
                SettingsPage::Voice => self.draw_voice_settings(interface),
                SettingsPage::Notifications => self.draw_notification_settings(interface),
            });
        self.settings_page = page;
        if close {
            self.settings_dialog = false;
            self.settings_changed_at = None;
            self.save_settings();
        }
        if close || page != SettingsPage::Voice {
            self.microphone_check.take();
        }
    }

    fn draw_profile_settings(&mut self, interface: &mut egui::Ui) {
        settings_ui::section(interface, "Имя в Campfire", |interface| {
            interface.add(
                egui::TextEdit::singleline(&mut self.settings.name)
                    .char_limit(40)
                    .desired_width(interface.available_width())
                    .hint_text("Введите имя"),
            );
            if self.handle.is_some() {
                interface.label(
                    RichText::new("Участники увидят новое имя при следующем входе в комнату.")
                        .color(MUTED)
                        .size(13.0),
                );
            }
            if interface.button("Взять ник из Steam").clicked() {
                self.actions.push(Action::SteamName);
            }
        });
    }

    fn draw_application_settings(&mut self, interface: &mut egui::Ui) {
        settings_ui::section(interface, "Диагностика", |interface| {
            interface.label("Версия приложения, настройки медиа и счётчики текущего сеанса.");
            if interface.button("Сохранить отчёт").clicked() {
                self.actions.push(Action::ExportDiagnostics);
            }
            if let Some(path) = &self.diagnostic_report
                && interface.button("Показать отчёт в папке").clicked()
            {
                self.actions.push(Action::Reveal(path.clone()));
            }
        });
        settings_ui::section(interface, "Анимации", |interface| {
            if settings_ui::row(
                interface,
                "Отключить анимации",
                "Мгновенные переходы и прокрутка.",
                |interface, _| {
                    settings_ui::toggle(
                        interface,
                        "Отключить анимации",
                        &mut self.settings.reduced_motion,
                    )
                },
            ) {
                crate::interface_motion::apply(interface.ctx(), self.settings.reduced_motion);
                self.settings_changed_at = Some(Instant::now());
            }
        });
        settings_ui::section(interface, "Отображение чата", |interface| {
            if settings_ui::row(
                interface,
                "Плотность сообщений",
                "Компактный режим скрывает аватары и уменьшает отступы.",
                |interface, width| {
                    let previous = self.settings.chat_density;
                    egui::ComboBox::from_id_salt("chat_density")
                        .width(width)
                        .selected_text(match previous {
                            crate::chat_layout::ChatDensity::Comfortable => "Обычная",
                            crate::chat_layout::ChatDensity::Compact => "Компактная",
                        })
                        .show_ui(interface, |interface| {
                            for (density, label) in [
                                (crate::chat_layout::ChatDensity::Comfortable, "Обычная"),
                                (crate::chat_layout::ChatDensity::Compact, "Компактная"),
                            ] {
                                interface.selectable_value(
                                    &mut self.settings.chat_density,
                                    density,
                                    label,
                                );
                            }
                        });
                    previous != self.settings.chat_density
                },
            ) {
                self.settings_changed_at = Some(Instant::now());
            }
        });
        settings_ui::section(interface, "Запуск и закрытие", |interface| {
            let mut startup = crate::desktop_integration::startup_enabled();
            let startup_changed = settings_ui::row(
                interface,
                "Автозапуск",
                "Открывать Campfire при входе в Windows.",
                |interface, _| settings_ui::toggle(interface, "Автозапуск Campfire", &mut startup),
            );
            if startup_changed && let Err(error) = crate::desktop_integration::set_startup(startup)
            {
                self.status = format!("Не удалось изменить автозапуск: {error:#}");
            }
            interface.separator();
            if settings_ui::row(
                interface,
                "Сворачивать в трей",
                "Закрытие окна сохраняет активный звонок.",
                |interface, _| {
                    interface
                        .add_enabled_ui(self.desktop.is_some(), |interface| {
                            settings_ui::toggle(
                                interface,
                                "Сворачивать в трей",
                                &mut self.settings.close_to_tray,
                            )
                        })
                        .inner
                },
            ) {
                self.settings_changed_at = Some(Instant::now());
            }
        });
        crate::application_shortcuts::show(interface, self.active_talk_shortcut());
        settings_ui::section(interface, "Завершение работы", |interface| {
            if interface
                .button(RichText::new("Выйти из Campfire").color(RED))
                .clicked()
            {
                self.exiting = true;
                interface
                    .ctx()
                    .send_viewport_cmd(egui::ViewportCommand::Close);
            }
        });
    }

    fn active_talk_shortcut(&self) -> Option<crate::talk_shortcut::TalkShortcut> {
        self.settings
            .push_to_talk
            .then_some(self.settings.talk_shortcut)
    }

    fn handle_application_shortcuts(&mut self, interface: &mut egui::Ui) {
        use crate::application_shortcuts::Shortcut;

        if interface.input_mut(|input| Shortcut::Fullscreen.take(input, None)) {
            self.actions.push(Action::ToggleFull);
        }
        if self.settings_dialog
            || self.profile_card.is_some()
            || self.room_dialog
            || self.share_dialog
            || self.invite_dialog
            || self.file_drop.pending.is_some()
            || self.missed_calls_dialog
            || self.incoming_call.is_some()
            || self.friend_request.is_some()
            || egui::Popup::is_any_open(interface.ctx())
        {
            return;
        }
        let talk_shortcut = self.active_talk_shortcut();
        if self.room_id.is_some()
            && interface.input_mut(|input| Shortcut::Search.take(input, talk_shortcut))
        {
            self.chat_search.open();
        }
        if self.chat_search.is_open() {
            return;
        }
        if interface.input_mut(|input| Shortcut::Settings.take(input, talk_shortcut)) {
            self.settings_dialog = true;
        }
        for (shortcut, action) in [
            (Shortcut::Mute, Action::ToggleMute),
            (Shortcut::Deafen, Action::ToggleDeafen),
        ] {
            if interface.input_mut(|input| shortcut.take(input, talk_shortcut)) {
                self.actions.push(action);
            }
        }
    }

    fn draw_voice_settings(&mut self, interface: &mut egui::Ui) {
        settings_ui::section(interface, "Активация голоса", |interface| {
            if crate::voice_activation::controls(
                interface,
                &mut self.settings.voice_activation,
                self.settings.push_to_talk,
            ) {
                self.settings_changed_at = Some(Instant::now());
            }
        });
        settings_ui::section(interface, "Устройства", |interface| {
            if settings_ui::row(interface, "Микрофон", "", |interface, width| {
                device_picker(
                    interface,
                    "input",
                    width,
                    &mut self.settings.input_device,
                    &self.input_devices,
                )
            }) {
                self.settings_changed_at = Some(Instant::now());
            }
            interface.separator();
            if settings_ui::row(
                interface,
                "Наушники или колонки",
                "",
                |interface, width| {
                    device_picker(
                        interface,
                        "output",
                        width,
                        &mut self.settings.output_device,
                        &self.output_devices,
                    )
                },
            ) {
                self.settings_changed_at = Some(Instant::now());
            }
            interface.separator();
            self.draw_microphone_gain(interface);
            interface.small("Выбор применяется к текущему звонку и звуку трансляций.");
            if interface.button("Обновить список устройств").clicked() {
                (self.input_devices, self.output_devices) = crate::audio::devices();
            }
        });
        settings_ui::section(
            interface,
            "Режим передачи голоса",
            |interface| {
                let previous_shortcut = self.settings.talk_shortcut;
                let previous_mode = self.settings.push_to_talk;
                interface.horizontal_wrapped(|interface| {
                    interface.selectable_value(
                        &mut self.settings.push_to_talk,
                        false,
                        "Открытый микрофон",
                    );
                    interface.selectable_value(&mut self.settings.push_to_talk, true, "По клавише");
                });
                if self.settings.push_to_talk {
                    interface.separator();
                    settings_ui::row(
                        interface,
                        "Клавиша",
                        "Сочетание работает и при фокусе на игре.",
                        |interface, width| {
                            egui::ComboBox::from_id_salt("talk_key")
                                .width(width)
                                .selected_text(self.settings.talk_shortcut.label())
                                .show_ui(interface, |interface| {
                                    for (key, label) in crate::talk_shortcut::available_keys() {
                                        interface.selectable_value(
                                            &mut self.settings.talk_shortcut.virtual_key,
                                            key,
                                            label,
                                        );
                                    }
                                });
                        },
                    );
                    settings_ui::row(interface, "Модификаторы", "", |interface, _| {
                        interface.horizontal_wrapped(|interface| {
                            interface.checkbox(&mut self.settings.talk_shortcut.control, "Ctrl");
                            interface.checkbox(&mut self.settings.talk_shortcut.alt, "Alt");
                            interface.checkbox(&mut self.settings.talk_shortcut.shift, "Shift");
                        });
                    });
                    settings_ui::row(
                        interface,
                        "Задержка отпускания",
                        "",
                        |interface, width| {
                            interface.spacing_mut().slider_width = (width - 58.0).max(45.0);
                            interface.add(
                                egui::Slider::new(
                                    &mut self.settings.talk_shortcut.release_delay_milliseconds,
                                    0..=500,
                                )
                                .suffix(" мс"),
                            );
                        },
                    );
                }
                self.settings.talk_shortcut.normalize();
                if previous_shortcut != self.settings.talk_shortcut
                    || previous_mode != self.settings.push_to_talk
                {
                    self.settings_changed_at = Some(Instant::now());
                }
            },
        );
        settings_ui::section(
            interface,
            "Проверка микрофона",
            |interface| {
                self.draw_microphone_check(interface);
            },
        );
    }

    fn draw_notification_settings(&mut self, interface: &mut egui::Ui) {
        settings_ui::section(
            interface,
            "Звуковые уведомления",
            |interface| {
                let previous = self.settings.notification_sounds;
                let preferences = &mut self.settings.notification_sounds;
                settings_ui::row(
                    interface,
                    "Входящий вызов",
                    "",
                    |interface, _| {
                        settings_ui::toggle(
                            interface,
                            "Звук входящего вызова",
                            &mut preferences.ringtone,
                        );
                    },
                );
                interface.separator();
                settings_ui::row(
                    interface,
                    "Вход и выход участников",
                    "",
                    |interface, _| {
                        settings_ui::toggle(
                            interface,
                            "Звук входа и выхода участников",
                            &mut preferences.participant_activity,
                        );
                    },
                );
                interface.separator();
                settings_ui::row(interface, "Громкость", "", |interface, width| {
                    interface.spacing_mut().slider_width = (width - 52.0).max(45.0);
                    interface.add(
                        egui::Slider::new(&mut preferences.volume_percent, 0..=100).suffix("%"),
                    );
                });
                if previous != *preferences {
                    self.settings_changed_at = Some(Instant::now());
                    if let Some(audio) = &self.audio {
                        audio.notification_volume(preferences.volume_percent);
                        if !preferences.ringtone {
                            audio.remove_peer("__ring");
                        }
                        if !preferences.participant_activity {
                            audio.remove_peer("__activity");
                        }
                    }
                }
                if interface.button("Прослушать пример").clicked() {
                    if let Err(error) = self.ensure_audio_output() {
                        self.status = error.to_string();
                    } else if let Some(audio) = &self.audio {
                        audio.participant_sound(
                            crate::notification_sounds::ActivitySound::Joined,
                            self.settings.notification_sounds.volume_percent,
                        );
                    }
                }
            },
        );
    }
    fn draw_room_entry(&mut self, context: &egui::Context) {
        let modal = egui::Modal::new(egui::Id::new("room_entry"))
            .backdrop_color(Color32::from_black_alpha(156))
            .frame(
                egui::Frame::new()
                    .fill(SURFACE)
                    .corner_radius(16)
                    .inner_margin(24),
            )
            .show(context, |interface| {
                interface.set_width(424.0);
                interface.spacing_mut().item_spacing.y = 12.0;
                interface.label(RichText::new("Добавить комнату").strong().size(24.0));
                egui::Frame::new()
                    .fill(interface_components::CONTROL_SURFACE)
                    .corner_radius(10)
                    .inner_margin(3)
                    .show(interface, |interface| {
                        interface.horizontal(|interface| {
                            for (entry, title) in [
                                (RoomEntry::Create, "Создать"),
                                (RoomEntry::Join, "По приглашению"),
                            ] {
                                let selected = self.room_entry == entry;
                                let button =
                                    egui::Button::new(RichText::new(title).color(if selected {
                                        ACCENT
                                    } else {
                                        MUTED
                                    }))
                                    .selected(selected)
                                    .corner_radius(7)
                                    .min_size(egui::vec2(116.0, 34.0));
                                if interface.add(button).clicked() {
                                    self.room_entry = entry;
                                    self.invalid_room_invite = false;
                                }
                            }
                        });
                    });
                let (field, primary, enabled) = match self.room_entry {
                    RoomEntry::Create => {
                        interface.label(RichText::new("Название комнаты").strong());
                        let field = interface.add(
                            egui::TextEdit::singleline(&mut self.new_room_name)
                                .char_limit(60)
                                .desired_width(f32::INFINITY)
                                .margin(egui::Margin::symmetric(12, 10))
                                .hint_text("Например, Вечер у костра"),
                        );
                        (
                            field,
                            "Создать комнату",
                            !self.new_room_name.trim().is_empty(),
                        )
                    }
                    RoomEntry::Join => {
                        interface.label(RichText::new("Приглашение").strong());
                        let field = interface.add(
                            egui::TextEdit::multiline(&mut self.invite_input)
                                .desired_rows(3)
                                .desired_width(f32::INFINITY)
                                .margin(egui::Margin::symmetric(12, 10))
                                .hint_text("Вставьте приглашение из Campfire"),
                        );
                        (
                            field,
                            "Войти в комнату",
                            !self.invite_input.trim().is_empty(),
                        )
                    }
                };
                if field.changed() {
                    self.invalid_room_invite = false;
                }
                if self.invalid_room_invite && self.room_entry == RoomEntry::Join {
                    interface.colored_label(
                        RED,
                        "Приглашение не распознано. Проверьте, что скопировали его целиком.",
                    );
                }
                let enter = self.room_entry == RoomEntry::Create
                    && field.lost_focus()
                    && interface.input(|input| input.key_pressed(egui::Key::Enter));
                interface
                    .with_layout(
                        egui::Layout::right_to_left(egui::Align::Center),
                        |interface| {
                            let submit = interface
                                .add_enabled(enabled, interface_components::primary_button(primary))
                                .clicked();
                            if enabled && (submit || enter) {
                                match self.room_entry {
                                    RoomEntry::Create => self.actions.push(Action::Create),
                                    RoomEntry::Join
                                        if Invite::parse(&self.invite_input).is_ok() =>
                                    {
                                        self.actions.push(Action::Join);
                                    }
                                    RoomEntry::Join => self.invalid_room_invite = true,
                                }
                            }
                            interface.button("Отмена").clicked()
                        },
                    )
                    .inner
            });
        if modal.inner || modal.should_close() {
            self.room_dialog = false;
            self.invalid_room_invite = false;
        }
    }

    fn dialogs(&mut self, context: &egui::Context) {
        if self.incoming_call.is_none()
            && self.friend_request.is_none()
            && self
                .profile_card
                .as_ref()
                .is_some_and(|profile| profile.show(context))
        {
            self.profile_card = None;
        }
        self.incoming_dialogs(context);
        self.outgoing_call_dialog(context);
        if self.room_dialog {
            self.draw_room_entry(context);
        }
        if self.invite_dialog {
            let mut open = true;
            egui::Window::new("Пригласить друзей")
                .open(&mut open)
                .collapsible(false)
                .default_width(440.0)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(context, |interface| {
                    interface.label(format!("Комната «{}»", self.room_name));
                    interface.label("Отправь это приглашение своим друзьям");
                    let mut code = self.invite_output.clone();
                    interface.add(
                        egui::TextEdit::multiline(&mut code)
                            .desired_rows(4)
                            .desired_width(f32::INFINITY),
                    );
                    if interface.button("Скопировать приглашение").clicked() {
                        context.copy_text(self.invite_output.clone());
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
                .show(context, |interface| {
                    interface.label("Что показать друзьям?");
                    if self.sources.is_empty() {
                        interface.label(if self.source_loading.is_some() {
                            "Ищем экраны и окна…"
                        } else {
                            "Нет доступных экранов или окон"
                        });
                    } else {
                        egui::ComboBox::from_id_salt("share_source")
                            .width(430.0)
                            .selected_text(&self.sources[self.selected_source].0)
                            .show_ui(interface, |interface| {
                                for (source_index, (name, _)) in self.sources.iter().enumerate() {
                                    interface.selectable_value(
                                        &mut self.selected_source,
                                        source_index,
                                        name,
                                    );
                                }
                            });
                        interface.add_space(10.0);
                        interface.label("Частота кадров");
                        interface.horizontal(|interface| {
                            interface.selectable_value(
                                &mut self.settings.screen_frames_per_second,
                                30,
                                "30 кадров/с",
                            );
                            interface.selectable_value(
                                &mut self.settings.screen_frames_per_second,
                                60,
                                "60 кадров/с",
                            );
                        });
                        interface.add(
                            egui::Slider::new(
                                &mut self.settings.screen_megabits_per_second,
                                5..=100,
                            )
                            .text("Мбит/с"),
                        );
                        interface.label(
                            RichText::new("Исходное разрешение до 4K — без уменьшения")
                                .color(MUTED),
                        );
                        interface.checkbox(
                            &mut self.settings.share_audio,
                            "Передавать звук демонстрации",
                        );
                        interface.add_space(12.0);
                        if interface.button("Начать трансляцию").clicked() {
                            self.actions.push(Action::StartShare);
                        }
                    }
                });
            self.share_dialog &= open;
        }
        if self.settings_dialog {
            self.draw_settings(context);
        }
        if !self.settings_dialog {
            self.microphone_check.take();
        }
    }
}
impl eframe::App for Campfire {
    fn logic(&mut self, context: &egui::Context, frame: &mut eframe::Frame) {
        if !self.settings_dialog
            || self.in_voice
            || context.input(|input| input.viewport().close_requested())
            || self.microphone_check.as_ref().is_some_and(|check| {
                !check.uses_devices(&self.settings.input_device, &self.settings.output_device)
            })
        {
            self.microphone_check.take();
        }
        if let Some(check) = &mut self.microphone_check {
            if check.take_clipped() {
                self.last_microphone_clip = Some(Instant::now());
            }
            match check.poll() {
                Ok(true) => {}
                Ok(false) => {
                    self.microphone_check.take();
                    self.status = "Проверка микрофона завершена".into();
                }
                Err(error) => {
                    self.microphone_check.take();
                    self.status = format!("Проверка микрофона: {error:#}");
                }
            }
        }
        let desktop_actions = self
            .desktop
            .as_ref()
            .map(|desktop| desktop.actions())
            .unwrap_or_default();
        for action in desktop_actions {
            match action {
                crate::desktop_integration::DesktopAction::Show => {
                    context.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                    context.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                    context.send_viewport_cmd(egui::ViewportCommand::Focus);
                }
                crate::desktop_integration::DesktopAction::Exit => {
                    self.exiting = true;
                    context.send_viewport_cmd(egui::ViewportCommand::Close);
                }
                crate::desktop_integration::DesktopAction::ToggleStartup => {
                    if let Err(error) = crate::desktop_integration::set_startup(
                        !crate::desktop_integration::startup_enabled(),
                    ) {
                        self.status = format!("Не удалось изменить автозапуск: {error:#}");
                    }
                }
            }
        }
        if context.input(|input| input.viewport().close_requested())
            && !self.exiting
            && self.settings.close_to_tray
            && self.desktop.is_some()
        {
            context.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            context.send_viewport_cmd(egui::ViewportCommand::Visible(false));
            self.window_preferences.flush();
            self.save_settings();
        }
        if !self.window_preferences.restore_mode(context) {
            self.window_preferences.observe(frame, self.fullscreen);
        }
        if self
            .settings_changed_at
            .is_some_and(|changed| changed.elapsed() >= Duration::from_millis(500))
        {
            self.settings_changed_at = None;
            self.save_settings();
        }
        self.poll_events();
        context.request_repaint_after(Duration::from_millis(
            if !self.players.is_empty() || self.sharing.is_some() {
                8
            } else if self.in_voice || self.microphone_check.is_some() {
                10
            } else {
                100
            },
        ));
    }
    fn ui(&mut self, interface: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.handle_application_shortcuts(interface);
        let room = self
            .room_id
            .as_deref()
            .filter(|_| self.handle.is_some())
            .map(|room_id| (room_id, self.room_name.as_str()));
        let room_open = room.is_some();
        if let Some(status) = self.file_drop.receive(interface.ctx(), room) {
            self.status = status;
        }
        if !self.missed_calls_dialog
            && !self.settings_dialog
            && !self.room_dialog
            && self.profile_card.is_none()
            && !self.chat_search.is_open()
            && interface.input(|input_state| input_state.key_pressed(egui::Key::Escape))
            && !self.chat_media.close_panel()
            && self.reply_to.take().is_none()
        {
            if self.fullscreen {
                self.actions.push(Action::ToggleFull);
            } else {
                self.focus = None;
                self.share_dialog = false;
                self.invite_dialog = false;
            }
        }
        if self.fullscreen {
            let (activity, hovering_toolbar, pointer_held) = interface.input(|input| {
                (
                    input.pointer.delta() != Vec2::ZERO
                        || input.pointer.any_pressed()
                        || input.events.iter().any(|event| {
                            matches!(
                                event,
                                egui::Event::Key { pressed: true, .. }
                                    | egui::Event::Text(_)
                                    | egui::Event::MouseWheel { .. }
                            )
                        }),
                    input.pointer.hover_pos().is_some_and(|position| {
                        self.fullscreen_controls
                            .toolbar_rectangle
                            .is_some_and(|rectangle| rectangle.contains(position))
                    }),
                    input.pointer.any_down(),
                )
            });
            let keep_visible = hovering_toolbar
                || pointer_held
                || egui::Popup::is_any_open(interface.ctx())
                || interface.ctx().egui_wants_keyboard_input()
                || self.share_dialog
                || self.settings_dialog
                || self.profile_card.is_some()
                || self.invite_dialog
                || self.room_dialog
                || self.file_drop.pending.is_some()
                || self.chat_search.is_open()
                || self.incoming_call.is_some()
                || self.friend_request.is_some();
            let controls_visible =
                self.fullscreen_controls
                    .visible(Instant::now(), activity, keep_visible);
            egui::CentralPanel::default()
                .frame(egui::Frame::new().fill(Color32::BLACK).inner_margin(10))
                .show(interface, |interface| {
                    self.draw_call_stage(interface, interface.available_size());
                });
            if controls_visible {
                let toolbar = egui::Area::new(egui::Id::new("full_controls"))
                    .anchor(egui::Align2::CENTER_BOTTOM, [0.0, -14.0])
                    .order(egui::Order::Foreground)
                    .movable(false)
                    .show(interface.ctx(), |interface| {
                        egui::Frame::new()
                            .fill(Color32::from_black_alpha(225))
                            .corner_radius(10)
                            .inner_margin(10)
                            .show(interface, |interface| {
                                interface.set_width(720.0);
                                interface.horizontal(|interface| {
                                    if interface_components::icon_button(
                                        interface,
                                        Icon::Back,
                                        false,
                                        "Вернуться к переписке",
                                    )
                                    .clicked()
                                    {
                                        self.actions.push(Action::ToggleFull);
                                    }
                                    self.call_controls(interface);
                                });
                            });
                    });
                self.fullscreen_controls.toolbar_rectangle = Some(toolbar.response.rect);
            } else if interface.input(|input| input.pointer.hover_pos().is_some()) {
                interface.ctx().set_cursor_icon(egui::CursorIcon::None);
            }
        } else {
            self.draw_room_rail(interface);
            let show_members =
                self.settings.show_members && self.room_id.is_some() && !self.friends_page;
            let (channel_rectangle, channel_maximum) =
                self.draw_channel_sidebar(interface, show_members);
            let members = show_members.then(|| self.member_list(interface));
            self.main_content(interface);
            self.resize_sidebar(interface, channel_rectangle, channel_maximum, true);
            if let Some((rectangle, maximum)) = members {
                self.resize_sidebar(interface, rectangle, maximum, false);
            }
        }
        self.dialogs(interface.ctx());
        if let Some((room_id, message_id)) = self.chat_search.show(
            interface.ctx(),
            self.room_id
                .as_deref()
                .map(|room_id| (room_id, self.room_name.as_str())),
            &self.messages,
        ) {
            self.actions.push(Action::JumpToMessage {
                room_id,
                message_id,
            });
        }
        if let Some(pending) = self.file_drop.show(interface.ctx(), room_open) {
            if self.room_id.as_ref() == Some(&pending.room_id)
                && let Some(handle) = &self.handle
            {
                let (queued, unsent) = pending.enqueue(&handle.commands);
                self.status = if unsent.is_some() {
                    format!(
                        "В очередь добавлено файлов: {queued}. Очередь недоступна; оставшиеся файлы можно отправить повторно"
                    )
                } else {
                    format!("В очередь добавлено файлов: {queued}")
                };
                self.file_drop.pending = unsent;
            } else {
                self.status = "Комната сменилась. Файлы не отправлены".into();
            }
        }
        if self.missed_calls_dialog
            && self.incoming_call.is_none()
            && self.friend_request.is_none()
            && self.settings.missed_calls.show(interface.ctx())
        {
            self.missed_calls_dialog = false;
        }
        self.apply_actions(interface.ctx());
    }
    fn on_exit(&mut self, graphics_context: Option<&eframe::glow::Context>) {
        self.window_preferences.flush();
        self.leave_room();
        if let Some(graphics_context) = graphics_context {
            for (_, mut renderer) in self.renderers.drain() {
                renderer.destroy(graphics_context);
            }
        }
        self.save_settings();
    }
}
fn device_picker(
    interface: &mut egui::Ui,
    id: &str,
    width: f32,
    selected: &mut String,
    devices: &crate::audio::DeviceList,
) -> bool {
    let previous = selected.clone();
    let name = devices
        .iter()
        .find(|(id, _)| id == selected)
        .map(|(_, name)| name.as_str())
        .unwrap_or("По умолчанию");
    egui::ComboBox::from_id_salt(id)
        .width(width)
        .truncate()
        .selected_text(name)
        .show_ui(interface, |interface| {
            interface.selectable_value(selected, String::new(), "По умолчанию");
            for (id, name) in devices {
                interface.selectable_value(selected, id.clone(), name);
            }
        });
    *selected != previous
}

fn voice_volume_controls(
    interface: &mut egui::Ui,
    volumes: &mut HashMap<String, u16>,
    peer_id: &str,
) -> bool {
    interface.label("Громкость голоса");
    let mut percentage = volumes.get(peer_id).copied().unwrap_or(100).min(200);
    let mut changed = interface
        .add(egui::Slider::new(&mut percentage, 0..=200).suffix("%"))
        .changed();
    if interface.button("Сбросить на 100%").clicked() {
        percentage = 100;
        changed = true;
    }
    if changed {
        volumes.insert(peer_id.to_owned(), percentage);
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn future_profile_with_changed_field_type_is_never_replaced() {
        let directory = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join(format!("future-profile-{}", crate::network::random_id()));
        std::fs::create_dir_all(&directory).unwrap();
        let path = directory.join("settings.json");
        let original = br#"{"schema_version":2,"name":{"changed":"type"}}"#;
        std::fs::write(&path, original).unwrap();
        assert!(load_settings(&directory).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), original);
        assert!(!directory.join("Recovery").exists());
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn legacy_profile_keeps_unknown_fields_when_saved() {
        let directory = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join(format!("legacy-profile-{}", crate::network::random_id()));
        std::fs::create_dir_all(&directory).unwrap();
        let path = directory.join("settings.json");
        std::fs::write(&path, br#"{"name":"Legacy","extension":{"enabled":true}}"#).unwrap();
        let loaded = load_settings(&directory).unwrap();
        assert_eq!(loaded.value.schema_version, 1);
        assert_eq!(loaded.value.name, "Legacy");
        assert_eq!(loaded.value.microphone_gain_percent, 100);
        crate::storage::save_json(&path, &loaded.value).unwrap();
        let value: serde_json::Value =
            serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        assert_eq!(value["extension"]["enabled"], true);
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn background_calls_require_an_explicit_profile_setting() {
        let legacy: Settings = serde_json::from_str("{}").unwrap();
        assert!(!legacy.close_to_tray);
        let opted_in: Settings = serde_json::from_str(r#"{"close_to_tray":true}"#).unwrap();
        assert!(opted_in.close_to_tray);
        let restored: Settings =
            serde_json::from_slice(&serde_json::to_vec(&opted_in).unwrap()).unwrap();
        assert!(restored.close_to_tray);
    }
    #[test]
    fn saved_audio_gains_survive_profile_reload_and_rename() {
        let mut settings = Settings::default();
        settings.voice_volumes.insert("alice-key".into(), 200);
        settings.voice_volumes.insert("bob-key".into(), 35);
        settings.microphone_gain_percent = 200;
        settings.name = "Renamed profile".into();
        let restored: Settings =
            serde_json::from_slice(&serde_json::to_vec(&settings).unwrap()).unwrap();
        assert_eq!(restored.voice_volumes["alice-key"], 200);
        assert_eq!(restored.voice_volumes["bob-key"], 35);
        assert_eq!(restored.microphone_gain_percent, 200);
        assert_eq!(restored.voice_volumes.get("new-friend"), None);
    }

    #[test]
    fn readable_setting_names_preserve_existing_profile_keys() {
        let legacy = serde_json::json!({"name": "Test", "screen_fps": 30, "screen_mbps": 25});
        let settings: Settings = serde_json::from_value(legacy).unwrap();
        assert_eq!(settings.screen_frames_per_second, 30);
        assert_eq!(settings.screen_megabits_per_second, 25);
        let serialized = serde_json::to_value(settings).unwrap();
        assert_eq!(serialized["screen_fps"], 30);
        assert_eq!(serialized["screen_mbps"], 25);
        assert!(serialized.get("screen_frames_per_second").is_none());
    }
}
