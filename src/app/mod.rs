mod actions;
mod call_view;
mod calls;
mod chat;
mod contacts;
mod events;
mod layout;
mod lifecycle;
mod navigation;
mod people;
mod rooms;
mod settings;
mod sharing;
mod shortcuts;
mod voice_settings;

#[cfg(test)]
mod tests;

use crate::call_states::CallTarget;
use crate::networking::room::{ChatMessage, Invite, Member, Presence, RoomHandle};
use crate::storage::DataPaths;
use crate::ui::settings::SettingsPage;
use crate::ui::theme;
use eframe::egui;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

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
    chat_density: crate::ui::chat::layout::ChatDensity,
    panel_widths: crate::ui::panel_widths::PanelWidths,
    notification_sounds: crate::notification_sounds::NotificationPreferences,
    name: String,
    input_device: String,
    output_device: String,
    microphone_gain_percent: u16,
    voice_activation: crate::media::voice_activation::VoiceActivation,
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
    room_filter: crate::ui::room_views::RoomFilter,
    only_streams: bool,
    show_members: bool,
    stream_volumes: HashMap<String, StreamVolume>,
    voice_volumes: HashMap<String, u16>,
    drafts: crate::chat_drafts::ChatDrafts,
    favorite_friends: HashSet<String>,
    friend_filter: crate::ui::friend_views::FriendFilter,
    friends: Vec<crate::networking::contacts::Friend>,
    missed_calls: crate::missed_calls::MissedCalls,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            schema_version: 1,
            extra: HashMap::new(),
            close_to_tray: false,
            reduced_motion: false,
            chat_density: crate::ui::chat::layout::ChatDensity::default(),
            panel_widths: crate::ui::panel_widths::PanelWidths::default(),
            notification_sounds: crate::notification_sounds::NotificationPreferences::default(),
            name: String::new(),
            input_device: String::new(),
            output_device: String::new(),
            microphone_gain_percent: 100,
            voice_activation: crate::media::voice_activation::VoiceActivation::default(),
            push_to_talk: false,
            talk_shortcut: crate::talk_shortcut::TalkShortcut::default(),
            last_invite: String::new(),
            screen_frames_per_second: 60,
            screen_megabits_per_second: 40,
            share_audio: true,
            rooms: vec![],
            favorite_rooms: HashSet::new(),
            room_filter: crate::ui::room_views::RoomFilter::All,
            only_streams: false,
            show_members: true,
            stream_volumes: HashMap::new(),
            voice_volumes: HashMap::new(),
            drafts: crate::chat_drafts::ChatDrafts::default(),
            favorite_friends: HashSet::new(),
            friend_filter: crate::ui::friend_views::FriendFilter::All,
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
    ReplyTo(crate::chat::replies::ReplyReference),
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
type SourceListResult = Result<Vec<(String, crate::media::screen::Source)>, String>;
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
    connection_status: HashMap<String, crate::networking::connection_status::ConnectionStatus>,
    messages: Vec<ChatMessage>,
    seen: HashSet<String>,
    downloaded: HashMap<String, std::path::PathBuf>,
    downloads: HashMap<String, Arc<crate::networking::files::progress::TransferProgress>>,
    file_verifications: HashMap<String, crate::ui::file_transfer::VerificationStatus>,
    own_id: String,
    room_id: Option<String>,
    room_name: String,
    pending_room_name: Option<String>,
    invite_output: String,
    invite_input: String,
    draft: String,
    reply_to: Option<crate::chat::replies::ReplyReference>,
    status: String,
    search: String,
    audio: Option<crate::media::audio::Audio>,
    microphone_check: Option<crate::media::microphone_check::MicrophoneCheck>,
    last_microphone_clip: Option<Instant>,
    in_voice: bool,
    muted: bool,
    deafened: bool,
    last_presence: Presence,
    presence_tick: Instant,
    last_spoke: Instant,
    sharing: Option<crate::media::screen::Sharing>,
    desktop_audio: Option<crate::media::desktop_audio::Capture>,
    sources: Vec<(String, crate::media::screen::Source)>,
    selected_source: usize,
    source_loading: Option<std::sync::mpsc::Receiver<SourceListResult>>,
    players: HashMap<String, crate::media::video::Player>,
    frames: HashMap<String, Arc<crate::media::video::DecodedVideoFrame>>,
    renderers: HashMap<String, crate::media::video_gl::Renderer>,
    graphics_context: Option<Arc<eframe::glow::Context>>,
    input_devices: crate::media::audio::DeviceList,
    output_devices: crate::media::audio::DeviceList,
    actions: Vec<Action>,
    file_drop: crate::file_drop::FileDrop,
    chat_media: crate::ui::chat::media::ChatMediaPicker,
    chat_search: crate::ui::chat::search::ChatSearch,
    profile_card: Option<crate::ui::profile_card::ProfileCard>,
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
    fullscreen_controls: crate::ui::fullscreen_controls::FullscreenControls,
    focus: Option<String>,
    voice_page: bool,
    brand: egui::TextureHandle,
    context: egui::Context,
    contacts: crate::networking::contacts::Service,
    contact_address: Option<iroh::EndpointAddr>,
    friend_online: HashMap<String, bool>,
    friend_request: Option<(String, crate::networking::contacts::Friend)>,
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
    window_preferences: crate::ui::window_preferences::WindowPreferences,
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
        mut window_preferences: crate::ui::window_preferences::WindowPreferences,
    ) -> Self {
        theme::apply_theme(&creation_context.egui_ctx);
        let chat_media = crate::ui::chat::media::ChatMediaPicker::new(paths.root.join("Media"));
        let mut settings = loaded_settings.value;
        crate::ui::motion::apply(&creation_context.egui_ctx, settings.reduced_motion);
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
        let (input_devices, output_devices) = crate::media::audio::devices();
        let contacts = crate::networking::contacts::start(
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
                include_bytes!("../../assets/Campfire.rgba"),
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
            chat_search: crate::ui::chat::search::ChatSearch::default(),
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
            fullscreen_controls: crate::ui::fullscreen_controls::FullscreenControls::default(),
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
}
