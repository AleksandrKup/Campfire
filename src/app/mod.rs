mod actions;
mod attachment_picker;
mod automatic_images;
mod call_layout;
mod call_selection;
mod call_view;
mod calls;
mod chat;
mod chat_timeline;
mod contact_controls;
mod contacts;
mod desktop_notifications;
mod direct_messages;
mod events;
mod friend_requests;
mod game_activity;
mod game_overlay;
mod history_retention;
mod invitations;
mod key_protection;
mod layout;
mod lifecycle;
mod live_quality;
mod mentions;
mod message_changes;
mod navigation;
mod people;
mod pinned_messages;
mod portable_updates;
mod private_calls;
mod profile_avatar;
mod profile_backup;
mod profile_import;
mod reactions;
mod room_access;
mod room_delegations;
mod rooms;
mod settings;
mod share_preview;
mod share_settings;
mod sharing;
mod shortcuts;
mod storage_settings;
mod stream_viewers;
mod stream_window;
mod text_channels;
mod unread_messages;
mod viewer_stream_stats;
mod voice_channels;
mod voice_settings;

#[cfg(all(test, windows))]
mod layout_fixture;
mod network_settings;
mod resume;
#[cfg(test)]
mod tests;

use crate::call_states::CallTarget;
use crate::localization::tr;
use crate::media::audio::NoiseSuppression;
use crate::media::screen::ShareResolution;
use crate::networking::room::{Invite, Member};
use crate::storage::DataPaths;
use crate::ui::settings::SettingsPage;
use crate::ui::theme;
use eframe::egui;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Instant;

pub(crate) const SETTINGS_SCHEMA_VERSION: u32 = 7;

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
    network_mode: crate::networking::mode::NetworkMode,
    #[serde(alias = "bypass_happ", alias = "bypass_happ_over_wifi")]
    bypass_vpn: bool,
    vpn_adapter: Option<crate::networking::vpn_bypass::AdapterChoice>,
    #[cfg(windows)]
    check_github_updates_at_startup: bool,
    #[cfg(windows)]
    github_update_checks: portable_updates::BackgroundChecks,
    #[cfg(test)]
    approve_room_invites_automatically: bool,
    schema_version: u32,
    #[serde(flatten)]
    extra: HashMap<String, serde_json::Value>,
    close_to_tray: bool,
    reduced_motion: bool,
    interface_language: String,
    #[serde(rename = "interface_scale_percent")]
    interface_scale: crate::ui::interface_scale::InterfaceScale,
    appearance: crate::ui::theme::Preferences,
    chat_density: crate::ui::chat::layout::ChatDensity,
    panel_widths: crate::ui::panel_widths::PanelWidths,
    notification_sounds: crate::notification_sounds::NotificationPreferences,
    desktop_notifications: crate::desktop_notifications::Preferences,
    name: String,
    input_device: String,
    profile_presence: crate::profile_presence::ProfilePresence,
    #[serde(skip_serializing_if = "Option::is_none")]
    avatar: Option<crate::profile_avatar::ProfileAvatar>,
    steam_avatar_dismissed: bool,
    game_activity: crate::game_activity::Preferences,
    room_nicknames: HashMap<String, String>,
    output_device: String,
    microphone_gain_percent: u16,
    echo_cancellation: bool,
    noise_suppression: NoiseSuppression,
    automatic_gain: bool,
    voice_activation: crate::media::voice_activation::VoiceActivation,
    push_to_talk: bool,
    talk_shortcut: crate::talk_shortcut::TalkShortcut,
    global_shortcuts: crate::global_shortcuts::Preferences,
    game_overlay: crate::ui::game_overlay::Preferences,
    show_call_chat: bool,
    last_invite: String,
    pending_room_admission: Option<String>,
    screen_resolution: ShareResolution,
    screen_encoder: crate::media::video::encoder_options::EncoderMode,
    #[serde(rename = "screen_fps")]
    screen_frames_per_second: u32,
    #[serde(rename = "screen_mbps")]
    screen_megabits_per_second: u32,
    screen_minimum_mbps: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    screen_automatic_bitrate: Option<bool>,
    share_audio: bool,
    share_audio_source: crate::media::desktop_audio::SourceSelection,
    rooms: Vec<SavedRoom>,
    favorite_rooms: HashSet<String>,
    room_filter: crate::ui::room_views::RoomFilter,
    only_streams: bool,
    hide_own_stream: bool,
    call_layouts: HashMap<String, call_layout::CallLayout>,
    show_members: bool,
    stream_volumes: HashMap<String, StreamVolume>,
    voice_volumes: HashMap<String, u16>,
    drafts: crate::chat_drafts::ChatDrafts,
    selected_text_channels: HashMap<String, crate::chat::channels::TextChannel>,
    selected_voice_channels: HashMap<String, crate::voice_channels::VoiceChannel>,
    favorite_friends: HashSet<String>,
    friend_filter: crate::ui::friend_views::FriendFilter,
    friends: Vec<crate::networking::contacts::Friend>,
    friend_requests: friend_requests::FriendRequests,
    blocked_contacts: HashMap<String, contact_controls::BlockedContact>,
    missed_calls: crate::missed_calls::MissedCalls,
    read_markers: crate::read_markers::ReadMarkers,
    pinned_messages: crate::chat::pins::PinnedMessages,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            network_mode: crate::networking::mode::NetworkMode::default(),
            bypass_vpn: false,
            vpn_adapter: None,
            #[cfg(windows)]
            check_github_updates_at_startup: true,
            #[cfg(windows)]
            github_update_checks: Default::default(),
            #[cfg(test)]
            approve_room_invites_automatically: true,
            schema_version: SETTINGS_SCHEMA_VERSION,
            extra: HashMap::new(),
            close_to_tray: false,
            reduced_motion: false,
            interface_language: crate::localization::DEFAULT_LANGUAGE.into(),
            interface_scale: crate::ui::interface_scale::InterfaceScale::default(),
            appearance: crate::ui::theme::Preferences::default(),
            chat_density: crate::ui::chat::layout::ChatDensity::default(),
            panel_widths: crate::ui::panel_widths::PanelWidths::default(),
            notification_sounds: crate::notification_sounds::NotificationPreferences::default(),
            desktop_notifications: Default::default(),
            name: String::new(),
            input_device: String::new(),
            profile_presence: crate::profile_presence::ProfilePresence::default(),
            avatar: None,
            steam_avatar_dismissed: false,
            game_activity: Default::default(),
            room_nicknames: HashMap::new(),
            output_device: String::new(),
            microphone_gain_percent: 100,
            echo_cancellation: false,
            noise_suppression: NoiseSuppression::Off,
            automatic_gain: false,
            voice_activation: crate::media::voice_activation::VoiceActivation::default(),
            push_to_talk: false,
            talk_shortcut: crate::talk_shortcut::TalkShortcut::default(),
            global_shortcuts: crate::global_shortcuts::Preferences::default(),
            game_overlay: Default::default(),
            show_call_chat: true,
            last_invite: String::new(),
            pending_room_admission: None,
            screen_resolution: ShareResolution::default(),
            screen_encoder: crate::media::video::encoder_options::EncoderMode::default(),
            screen_frames_per_second: 60,
            screen_megabits_per_second: 40,
            screen_minimum_mbps: 40,
            screen_automatic_bitrate: None,
            share_audio: true,
            share_audio_source: Default::default(),
            rooms: vec![],
            favorite_rooms: HashSet::new(),
            room_filter: crate::ui::room_views::RoomFilter::All,
            only_streams: false,
            hide_own_stream: false,
            call_layouts: HashMap::new(),
            show_members: true,
            stream_volumes: HashMap::new(),
            voice_volumes: HashMap::new(),
            drafts: crate::chat_drafts::ChatDrafts::default(),
            selected_text_channels: HashMap::new(),
            selected_voice_channels: HashMap::new(),
            favorite_friends: HashSet::new(),
            friend_filter: crate::ui::friend_views::FriendFilter::All,
            friends: vec![],
            friend_requests: friend_requests::FriendRequests::default(),
            blocked_contacts: HashMap::new(),
            missed_calls: crate::missed_calls::MissedCalls::default(),
            read_markers: crate::read_markers::ReadMarkers::default(),
            pinned_messages: crate::chat::pins::PinnedMessages::default(),
        }
    }
}
impl Settings {
    fn fill_missing_steam_profile(
        &mut self,
        lookup: impl FnOnce(bool) -> Option<crate::steam::SteamProfile>,
    ) -> bool {
        let needs_name = self.name.trim().is_empty();
        let needs_avatar = self.avatar.is_none() && !self.steam_avatar_dismissed;
        if !needs_name && !needs_avatar {
            return false;
        }
        let Some(profile) = lookup(needs_avatar) else {
            if needs_name {
                self.name = tr!(friend).into();
            }
            return false;
        };
        let imported_avatar = needs_avatar && profile.avatar.is_some();
        if imported_avatar {
            self.avatar = profile.avatar;
        }
        if needs_name {
            self.name = profile.nickname;
        }
        needs_name || imported_avatar
    }

    fn screen_bitrate_limit(&self) -> Option<u32> {
        (self.screen_automatic_bitrate == Some(false)).then_some(self.screen_megabits_per_second)
    }

    fn screen_floor_range(&self) -> std::ops::RangeInclusive<u32> {
        0..=self.screen_bitrate_limit().unwrap_or(100)
    }

    fn screen_ceiling_range(&self) -> std::ops::RangeInclusive<u32> {
        self.screen_minimum_mbps.max(5)..=100
    }

    fn normalize_screen_bitrate(&mut self) {
        self.screen_megabits_per_second = self.screen_megabits_per_second.clamp(5, 100);
        // Preserve an existing profile's explicitly chosen manual ceiling below 40.
        self.screen_minimum_mbps = self
            .screen_minimum_mbps
            .min(*self.screen_floor_range().end());
    }

    fn contact_profile(&self) -> crate::networking::contacts::Profile {
        let mut presence = self.profile_presence.normalized();
        presence.activity = None;
        crate::networking::contacts::Profile {
            name: self.name.clone(),
            presence,
            avatar: self.avatar.clone(),
        }
    }
    fn room_display_name(&self, room_id: Option<&str>) -> String {
        room_id
            .and_then(|room_id| self.room_nicknames.get(room_id))
            .and_then(|name| crate::networking::room::normalized_display_name(name))
            .or_else(|| crate::networking::room::normalized_display_name(&self.name))
            .unwrap_or_else(|| "Друг".into())
    }
}

pub(crate) fn load_settings(
    directory: &std::path::Path,
) -> anyhow::Result<crate::storage::LoadedJson<Settings>> {
    // Check the version before decoding fields whose types a future release may
    // change. Otherwise an unsupported profile could be mistaken for corruption.
    let mut published_schema = None;
    for filename in ["settings.json", "settings.backup.json"] {
        if let Ok(bytes) = std::fs::read(directory.join(filename))
            && let Ok(header) = serde_json::from_slice::<serde_json::Value>(&bytes)
            && let Some(version) = header
                .get("schema_version")
                .and_then(|value| value.as_u64())
        {
            if filename == "settings.json" {
                published_schema = Some(version);
            }
            anyhow::ensure!(
                version <= u64::from(SETTINGS_SCHEMA_VERSION),
                "Профиль создан более новой версией Campfire. Обновите приложение; настройки сохранены без изменений."
            );
        }
    }
    let mut loaded = crate::storage::load_json_recover::<Settings>(
        &directory.join("settings.json"),
        |settings| {
            anyhow::ensure!(
                settings.schema_version <= SETTINGS_SCHEMA_VERSION,
                "Профиль создан более новой версией Campfire. Обновите приложение; настройки сохранены без изменений."
            );
            Ok(())
        },
    )?;
    loaded.value.schema_version = SETTINGS_SCHEMA_VERSION;
    loaded.value.missed_calls.truncate();
    loaded.value.friends.retain(|friend| {
        !loaded
            .value
            .blocked_contacts
            .contains_key(&friend.address.id.to_string())
    });
    // Publish compatibility protection before any network endpoint can start.
    // Recovery may have replaced a newer header with a legacy backup.
    if published_schema != Some(u64::from(SETTINGS_SCHEMA_VERSION)) || loaded.notice.is_some() {
        crate::storage::save_json(&directory.join("settings.json"), &loaded.value)?;
    }
    Ok(loaded)
}

pub(crate) fn validate_import_settings(json: &str) -> anyhow::Result<String> {
    let settings: Settings = serde_json::from_str(json)?;
    anyhow::ensure!(
        settings.schema_version <= SETTINGS_SCHEMA_VERSION,
        "Профиль создан более новой версией Campfire. Обновите приложение"
    );
    Ok(settings.name)
}

enum Action {
    PrepareOrganizerInvitation,
    SetAdmissionDelegation {
        room_id: String,
        member: iroh::PublicKey,
        may_admit: bool,
    },
    SetSharedPin {
        room_id: String,
        key: crate::chat::MessageKey,
        pinned: bool,
    },
    SetMemberAccess {
        member: iroh::PublicKey,
        revoked: bool,
    },
    ToggleGameOverlay,
    SetHistoryRetention(crate::history::retention::RetentionPeriod),
    RunHistoryCleanup,
    ExportDiagnostics,
    Create,
    Join,
    SelectRoom(usize),
    RemoveSavedRoom(String),
    LeaveRoom,
    JoinVoice,
    EndCall,
    ToggleMute,
    ToggleDeafen,
    ShowShare,
    PreviewShare,
    StartShare,
    StopShare,
    ToggleOwnStream,
    Watch(String),
    StopWatch(String),
    OpenStreamWindow(String),
    StreamVolume(String, StreamVolume),
    VoiceVolume(String),
    ToggleFavorite(String),
    ToggleFavoriteRoom(String),
    Focus(String),
    ToggleFull,
    ToggleCallChat,
    Attach,
    #[cfg(windows)]
    PasteRoomImage,
    Send,
    MarkRoomRead(String),
    MarkChannelRead {
        room_id: String,
        channel: crate::chat::channels::TextChannel,
    },
    SelectTextChannel(crate::chat::channels::TextChannel),
    SelectVoiceChannel(crate::voice_channels::VoiceChannel),
    ReplyTo(crate::chat::replies::ReplyReference),
    Reveal(std::path::PathBuf),
    SteamName,
    AddFriend(String),
    AcceptFriend,
    DeclineFriend,
    ShowFriendRequest(String),
    CancelFriendRequest(String),
    ConfirmContactRemoval {
        id: String,
        block: bool,
    },
    RemoveContact {
        id: String,
        block: bool,
    },
    UnblockContact(String),
    CallRoom,
    StartSelectedCall {
        room_id: String,
        targets: Vec<CallTarget>,
    },
    CallFriend(String),
    PrivateCall(Vec<String>),
    CancelInvitation(CallTarget),
    DismissInvitation(CallTarget),
    JumpToMessage {
        room_id: String,
        message_key: crate::chat::MessageKey,
    },
    SetMessagePinned {
        room_id: String,
        key: crate::chat::MessageKey,
        pinned: bool,
    },
    SetReaction {
        room_id: String,
        change: crate::chat::reactions::ReactionChange,
    },
    AcceptCall,
    EditMessage {
        room_id: String,
        key: crate::chat::MessageKey,
    },
    DeleteMessage {
        room_id: String,
        key: crate::chat::MessageKey,
    },
    SubmitMessageChange {
        room_id: String,
        key: crate::chat::MessageKey,
        operation: crate::chat::revisions::MessageOperation,
    },
    DeclineCall,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum RoomEntry {
    #[default]
    Create,
    Join,
}
type SourceListResult = Result<Vec<(String, crate::media::screen::Source)>, String>;
#[derive(Clone)]
enum Tile {
    Stream(Member),
    Person(Member),
}
impl Tile {
    fn key(&self) -> call_layout::TileKey {
        match self {
            Self::Stream(member) => call_layout::TileKey::Stream(member.address.id.to_string()),
            Self::Person(member) => call_layout::TileKey::Person(member.address.id.to_string()),
        }
    }
}
pub struct Campfire {
    game_activity: crate::game_activity::Activity,
    storage_state: storage_settings::StorageState,
    desktop_notifications: crate::desktop_notifications::Notifications,
    friend_notifications: crate::desktop_notifications::FriendNotifications,
    active_network_mode: crate::networking::mode::NetworkMode,
    active_vpn_adapter: Option<String>,
    paths: DataPaths,
    history_storage: crate::history::HistoryStorage,
    history_retention: history_retention::HistoryRetentionState,
    diagnostic_report: Option<std::path::PathBuf>,
    graphics_diagnostics:
        Option<Result<Vec<crate::media::video::encoder_options::Adapter>, String>>,
    notice_browser: crate::third_party_notices::NoticeBrowser,
    message_changes: message_changes::MessageChangesState,
    profile_backup: profile_backup::ProfileBackup,
    portable_update_job: portable_updates::PortableUpdateJob,
    all_history: crate::ui::chat::search::all_rooms::AllRoomsSearch,
    profile_import: profile_import::ProfileImport,
    #[cfg(windows)]
    key_protection: key_protection::KeyProtection,
    room: rooms::RoomSession,
    chat: chat::ChatState,
    call: calls::CallState,
    settings: Settings,
    invite_input: String,
    status: String,
    search: String,
    microphone_check: Option<crate::media::microphone_check::MicrophoneCheck>,
    last_microphone_clip: Option<Instant>,
    encoder_workers:
        Arc<crate::media::codec_workers::CodecWorkers<crate::media::video::VideoEncoder>>,
    sharing: Option<crate::media::screen::Sharing>,
    pending_share: Option<sharing::PendingShare>,
    share_preview: Option<share_preview::SharePreview>,
    desktop_audio: Option<crate::media::desktop_audio::Capture>,
    sources: Vec<(String, crate::media::screen::Source)>,
    selected_source: usize,
    selected_audio_window: Option<String>,
    #[cfg(target_os = "linux")]
    wayland_audio_apps: sharing::WaylandAudioApps,
    source_loading: Option<std::sync::mpsc::Receiver<SourceListResult>>,
    decoder_workers: crate::media::video::PlayerWorkers,
    players: HashMap<String, crate::media::video::Player>,
    frames: HashMap<String, Arc<crate::media::video::DecodedVideoFrame>>,
    renderers: HashMap<String, crate::media::video_gl::Renderer>,
    stream_window: Option<stream_window::StreamWindow>,
    game_overlay: game_overlay::GameOverlay,
    graphics_context: Option<Arc<eframe::glow::Context>>,
    input_devices: crate::media::audio::DeviceList,
    output_devices: crate::media::audio::DeviceList,
    actions: Vec<Action>,
    file_drop: crate::file_drop::FileDrop,
    attachment_picker: attachment_picker::AttachmentPicker,
    profile_card: Option<crate::ui::profile_card::ProfileCard>,
    avatar_editor: profile_avatar::AvatarEditor,
    friend_avatars: profile_avatar::FriendAvatars,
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
    direct_chat: direct_messages::DirectChat,
    contact_address: Option<iroh::EndpointAddr>,
    friend_online: HashMap<String, bool>,
    friend_presences: HashMap<String, crate::profile_presence::ProfilePresence>,
    friend_request: Option<String>,
    request_deliveries: HashMap<String, Instant>,
    contact_removal: Option<(String, bool)>,
    contact_list_dirty: bool,
    contact_profile_dirty: bool,
    friends_page: bool,
    missed_calls_dialog: bool,
    settings_changed_at: Option<Instant>,
    window_preferences: crate::ui::window_preferences::WindowPreferences,
    friend_search: String,
    desktop: Option<crate::desktop_integration::DesktopIntegration>,
    resume_monitor: Option<crate::network_resume::Monitor>,
    global_shortcuts: Result<crate::global_shortcuts::Registration, String>,
    exiting: bool,
    #[cfg(test)]
    main_ui_frames: usize,
}

impl Campfire {
    pub fn new(
        creation_context: &eframe::CreationContext<'_>,
        paths: DataPaths,
        loaded_settings: crate::storage::LoadedJson<Settings>,
        mut window_preferences: crate::ui::window_preferences::WindowPreferences,
    ) -> Self {
        crate::localization::select(&loaded_settings.value.interface_language);
        theme::apply_theme(&creation_context.egui_ctx);
        // The chat composer and virtualized message list can each correct
        // their layout while opening a room. Present only the settled pass.
        creation_context.egui_ctx.options_mut(|options| {
            options.max_passes = std::num::NonZeroUsize::new(3).unwrap();
        });
        theme::apply_preferences(&creation_context.egui_ctx, loaded_settings.value.appearance);
        let chat = chat::ChatState::new(paths.root.join("Media"));
        let history_storage = crate::history::HistoryStorage::new(paths.chats.clone());
        let history_retention = history_retention::HistoryRetentionState::load(&paths.settings);
        let mut settings = loaded_settings.value;
        let friend_avatars = profile_avatar::FriendAvatars::open(
            &paths.settings,
            settings.friends.iter().map(|friend| friend.address.id),
        );
        let notice_browser = crate::third_party_notices::NoticeBrowser::load(&paths.settings);
        crate::ui::motion::apply(&creation_context.egui_ctx, settings.reduced_motion);
        settings
            .interface_scale
            .initialize(&creation_context.egui_ctx);
        let status = [
            loaded_settings.notice,
            window_preferences.take_notice(),
            history_retention.notice(),
            notice_browser.notification(),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" ");
        settings.talk_shortcut.normalize();
        settings.microphone_gain_percent = settings
            .microphone_gain_percent
            .min(crate::media::audio::MAX_MICROPHONE_GAIN_PERCENT);
        settings.voice_activation.normalize();
        settings.panel_widths.normalize();
        settings.notification_sounds.volume_percent =
            settings.notification_sounds.volume_percent.min(100);
        let imported_steam_profile =
            settings.fill_missing_steam_profile(crate::steam::local_profile);
        if ![30, 60].contains(&settings.screen_frames_per_second) {
            settings.screen_frames_per_second = 60;
        }
        settings.normalize_screen_bitrate();
        settings.profile_presence.activity = None;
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
        let active_network_mode = settings.network_mode;
        let active_vpn_adapter = settings
            .vpn_adapter
            .as_ref()
            .filter(|_| settings.bypass_vpn)
            .map(|adapter| adapter.id.clone());
        if settings.bypass_vpn {
            crate::networking::vpn_bypass::configure(settings.vpn_adapter.as_ref());
        }
        let contacts = crate::networking::contacts::start_shared(
            paths.settings.clone(),
            settings.contact_profile(),
            settings.friends.clone(),
            active_network_mode,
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
        #[cfg(windows)]
        window_preferences.restore(creation_context);
        let (desktop, desktop_status) = match crate::desktop_integration::DesktopIntegration::new(
            creation_context,
            &creation_context.egui_ctx,
        ) {
            Ok(desktop) => (Some(desktop), String::new()),
            Err(error) => (None, tr!(system_tray_unavailable, error = error)),
        };
        let mut application = Self {
            resume_monitor: crate::network_resume::Monitor::new(creation_context.egui_ctx.clone())
                .inspect_err(|error| eprintln!("Уведомления возобновления сети: {error:#}"))
                .ok(),
            global_shortcuts: crate::global_shortcuts::Registration::new(
                creation_context,
                &creation_context.egui_ctx,
            )
            .map_err(|error| tr!(global_shortcuts_unavailable, error = error)),
            desktop,
            game_activity: Default::default(),
            storage_state: Default::default(),
            desktop_notifications: Default::default(),
            friend_notifications: Default::default(),
            exiting: false,
            #[cfg(test)]
            main_ui_frames: 0,
            paths,
            history_storage,
            history_retention,
            diagnostic_report: None,
            graphics_diagnostics: None,
            notice_browser,
            message_changes: Default::default(),
            profile_backup: profile_backup::ProfileBackup::default(),
            portable_update_job: portable_updates::PortableUpdateJob::default(),
            all_history: crate::ui::chat::search::all_rooms::AllRoomsSearch::default(),
            profile_import: profile_import::ProfileImport::default(),
            #[cfg(windows)]
            key_protection: Default::default(),
            active_network_mode,
            active_vpn_adapter,
            room: rooms::RoomSession::new(),
            chat,
            call: calls::CallState::new(),
            settings,
            invite_input: String::new(),
            status: [status, desktop_status]
                .into_iter()
                .filter(|message| !message.is_empty())
                .collect::<Vec<_>>()
                .join(" "),
            search: String::new(),
            microphone_check: None,
            last_microphone_clip: None,
            encoder_workers: Arc::default(),
            sharing: None,
            pending_share: None,
            share_preview: None,
            desktop_audio: None,
            sources: vec![],
            selected_source: 0,
            selected_audio_window: None,
            #[cfg(target_os = "linux")]
            wayland_audio_apps: Default::default(),
            source_loading: None,
            decoder_workers: Default::default(),
            players: HashMap::new(),
            frames: HashMap::new(),
            renderers: HashMap::new(),
            stream_window: None,
            game_overlay: Default::default(),
            graphics_context: creation_context.gl.clone(),
            input_devices,
            output_devices,
            actions: vec![],
            file_drop: crate::file_drop::FileDrop::default(),
            attachment_picker: Default::default(),
            profile_card: None,
            avatar_editor: Default::default(),
            friend_avatars,
            room_dialog: false,
            room_entry: RoomEntry::default(),
            invalid_room_invite: false,
            settings_dialog: false,
            settings_page: SettingsPage::default(),
            invite_dialog: false,
            share_dialog: false,
            new_room_name: tr!(our_room).into(),
            fullscreen: false,
            fullscreen_controls: crate::ui::fullscreen_controls::FullscreenControls::default(),
            focus: None,
            voice_page: false,
            brand,
            context: creation_context.egui_ctx.clone(),
            contacts,
            direct_chat: Default::default(),
            contact_address: None,
            friend_online: HashMap::new(),
            friend_presences: HashMap::new(),
            friend_request: None,
            request_deliveries: HashMap::new(),
            contact_removal: None,
            contact_list_dirty: false,
            contact_profile_dirty: false,
            friends_page: false,
            missed_calls_dialog: false,
            settings_changed_at: imported_steam_profile.then(Instant::now),
            window_preferences,
            friend_search: String::new(),
        };
        application.resume_pending_room();
        application
    }
}
