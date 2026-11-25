mod actions;
mod attachment_picker;
mod call_layout;
mod call_selection;
mod call_view;
mod calls;
mod chat;
mod chat_timeline;
mod contact_controls;
mod contacts;
mod desktop_notifications;
mod device_settings;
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
mod update;
mod view;
mod viewer_stream_stats;
mod voice_channels;
mod voice_settings;

#[cfg(all(test, windows))]
mod layout_fixture;
mod network_settings;
mod resume;
#[cfg(test)]
mod tests;

use crate::localization::tr;
#[cfg(test)]
use crate::media::audio::NoiseSuppression;
use crate::media::device_catalog::{DesktopDeviceCatalog, DeviceScan};
use crate::networking::room::{Invite, Member};
#[cfg(test)]
use crate::profile_settings::{SETTINGS_SCHEMA_VERSION, load as load_settings};
use crate::profile_settings::{SavedRoom, Settings};
use crate::storage::DataPaths;
use crate::ui::settings::SettingsPage;
use crate::ui::theme;
use campfire_application::devices::{AudioDevices, GraphicsAdapter};
#[cfg(test)]
use campfire_application::screen_share::ShareResolution;
use campfire_presentation::calls as call_presentation;
use eframe::egui;
use std::collections::HashMap;
use std::time::Instant;
use update::Action;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum RoomEntry {
    #[default]
    Create,
    Join,
}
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
    active_network_mode: crate::networking::mode::NetworkMode,
    active_vpn_adapter: Option<String>,
    paths: DataPaths,
    history_storage: crate::history::HistoryService,
    history_retention: history_retention::HistoryRetentionState,
    diagnostic_report: Option<std::path::PathBuf>,
    device_catalog: DesktopDeviceCatalog,
    audio_device_scan: Option<DeviceScan<AudioDevices>>,
    graphics_adapter_scan: Option<DeviceScan<Vec<GraphicsAdapter>>>,
    graphics_diagnostics: Option<Result<Vec<GraphicsAdapter>, String>>,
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
    encoder_workers: crate::media::share_session::EncoderPool,
    sharing: Option<crate::media::screen::Sharing>,
    pending_share: Option<
        campfire_application::screen_share::PendingShare<
            crate::media::share_session::PreparedShare,
        >,
    >,
    share_preview: Option<share_preview::SharePreview>,
    desktop_audio: Option<crate::media::desktop_audio::Capture>,
    sources: Vec<(String, campfire_application::capture_catalog::ScreenSource)>,
    selected_source: usize,
    selected_audio_window: Option<String>,
    #[cfg(target_os = "linux")]
    wayland_audio_apps: sharing::WaylandAudioApps,
    capture_sources: campfire_application::capture_catalog::CaptureSources<
        crate::media::screen::DesktopCaptureCatalog,
    >,
    decoder_workers: crate::media::video::PlayerWorkers,
    playback: campfire_application::playback::Playback<crate::media::video::Player>,
    video_presentation: crate::media::video_gl::VideoPresentation,
    stream_window: Option<stream_window::StreamWindow>,
    game_overlay: game_overlay::GameOverlay,
    audio_devices: AudioDevices,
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
    call_presentation: call_presentation::Model,
    fullscreen_controls: crate::ui::fullscreen_controls::FullscreenControls,
    voice_page: bool,
    brand: egui::TextureHandle,
    context: egui::Context,
    contacts: crate::networking::desktop::ContactsConnection,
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

pub(crate) struct Services {
    pub(crate) video_presentation: crate::media::video_gl::VideoPresentation,
    pub(crate) encoders: crate::media::share_session::EncoderPool,
    pub(crate) decoders: crate::media::video::PlayerWorkers,
    pub(crate) device_catalog: DesktopDeviceCatalog,
    pub(crate) capture_catalog: crate::media::screen::DesktopCaptureCatalog,
    pub(crate) history: crate::history::HistoryService,
    pub(crate) retention_settings: Box<dyn campfire_application::history::RetentionSettings>,
    pub(crate) start_contacts:
        fn(&std::path::Path, &Settings) -> crate::networking::desktop::ContactsConnection,
}

impl Campfire {
    #[cfg(test)]
    pub fn new(
        creation_context: &eframe::CreationContext<'_>,
        paths: DataPaths,
        loaded_settings: crate::storage::LoadedJson<Settings>,
        window_preferences: crate::ui::window_preferences::WindowPreferences,
    ) -> Self {
        let services = crate::bootstrap::desktop_services(&paths, creation_context);
        Self::with_services(
            creation_context,
            paths,
            loaded_settings,
            window_preferences,
            services,
        )
    }

    pub(crate) fn with_services(
        creation_context: &eframe::CreationContext<'_>,
        paths: DataPaths,
        loaded_settings: crate::storage::LoadedJson<Settings>,
        mut window_preferences: crate::ui::window_preferences::WindowPreferences,
        services: Services,
    ) -> Self {
        let Services {
            video_presentation,
            encoders: encoder_workers,
            decoders: decoder_workers,
            capture_catalog,
            device_catalog,
            history: history_storage,
            retention_settings,
            start_contacts,
        } = services;
        crate::localization::select(&loaded_settings.value.interface_language);
        theme::apply_theme(&creation_context.egui_ctx);
        theme::apply_preferences(&creation_context.egui_ctx, loaded_settings.value.appearance);
        let chat = chat::ChatState::new(paths.root.join("Media"));
        let history_retention = history_retention::HistoryRetentionState::load(retention_settings);
        let mut settings = loaded_settings.value;
        let friend_avatars = profile_avatar::FriendAvatars::open(
            &paths.settings,
            settings.friends.iter().map(|friend| friend.address.id),
        );
        let notice_browser = crate::third_party_notices::NoticeBrowser::load(&paths.settings);
        crate::ui::motion::apply(&creation_context.egui_ctx, settings.reduced_motion);
        crate::ui::interface_scale::initialize(
            &mut settings.interface_scale,
            &creation_context.egui_ctx,
        );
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
        crate::talk_shortcut::normalize(&mut settings.talk_shortcut);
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
        let active_network_mode = settings.network_mode;
        let active_vpn_adapter = settings
            .vpn_adapter
            .as_ref()
            .filter(|_| settings.bypass_vpn)
            .map(|adapter| adapter.id.clone());
        let contacts = start_contacts(&paths.settings, &settings);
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
                include_bytes!(concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/../../assets/Campfire.rgba"
                )),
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
            resume_monitor: crate::network_resume::Monitor::new({
                let context = creation_context.egui_ctx.clone();
                move |delay| context.request_repaint_after(delay)
            })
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
            exiting: false,
            #[cfg(test)]
            main_ui_frames: 0,
            paths,
            history_storage,
            history_retention,
            diagnostic_report: None,
            device_catalog,
            audio_device_scan: None,
            graphics_adapter_scan: None,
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
            encoder_workers,
            sharing: None,
            pending_share: None,
            share_preview: None,
            desktop_audio: None,
            sources: vec![],
            selected_source: 0,
            selected_audio_window: None,
            #[cfg(target_os = "linux")]
            wayland_audio_apps: Default::default(),
            capture_sources: campfire_application::capture_catalog::CaptureSources::new(
                capture_catalog,
            ),
            decoder_workers,
            playback: Default::default(),
            video_presentation,
            stream_window: None,
            game_overlay: Default::default(),
            audio_devices: Default::default(),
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
            call_presentation: Default::default(),
            fullscreen_controls: crate::ui::fullscreen_controls::FullscreenControls::default(),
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
        application.refresh_audio_devices();
        application.resume_pending_room();
        application
    }
}
