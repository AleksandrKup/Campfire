use crate::system_tray::{SystemTray, Visibility};
use crate::{VoiceCopy, WindowActivation};
use campfire_application::{
    build_information::ReportExporter,
    chat::history_search::HistorySearch,
    contacts::{RoomParticipant, Workspace as ContactWorkspace},
    desktop::TrayPlatform,
    history::retention::Workspace as RetentionWorkspace,
    live_video::VideoSource,
    network_settings::Workspace as NetworkWorkspace,
    notifications::{self, Workspace as NotificationWorkspace},
    profile::{
        Avatar, Language, StartupNotice, Workspace as ProfileWorkspace,
        avatar_settings::Workspace as AvatarWorkspace, backup::Workspace as BackupWorkspace,
    },
    room::{RoomInfo, RoomWorkspace, TextChannel, VoiceState},
    screen_share::Workspace as ScreenShareWorkspace,
    voice::settings::Workspace as VoiceWorkspace,
};
use iced::window;
use std::{
    cell::RefCell,
    collections::{HashMap, VecDeque},
    sync::Arc,
    time::{Duration, Instant},
};

pub(crate) mod appearance;
mod call_controls;
mod call_panel;
mod chat;
mod chat_actions;
mod chat_media;
mod chat_mentions;
mod chat_state;
mod chat_web;
mod contacts;
pub(crate) mod context_menu;
mod game_overlay;
mod history_search;
mod layout;
mod local_shortcuts;
mod message;
mod navigation;
mod panel_focus;
mod participant_voice;
mod profile_card;
mod quality;
mod reactions;
mod room_drafts;
mod room_entry;
mod room_events;
mod room_files;
mod room_management;
mod room_state;
mod room_status;
mod roster;
mod screen_share;
mod settings;
mod sidebar_resize;
mod stream_window;
mod subscriptions;
mod talk_input;
mod timeline;
#[cfg(feature = "ui-fixture")]
mod ui_fixture;
mod update;
mod welcome_fire;
mod window_geometry;
mod window_lifecycle;
use layout::window_view;
use message::Message;
use subscriptions::{Events, subscriptions};
use update::update;

pub use call_panel::CallCopy;
pub use chat_actions::ChatActionsCopy;
pub use contacts::ContactsCopy;
pub use game_overlay::{OverlayCopy, OverlayPlatform, ShortcutStatus};
pub use history_search::HistorySearchCopy;
pub use participant_voice::ParticipantVoiceCopy;
pub use reactions::ReactionCopy;
pub use room_entry::RoomEntryCopy;
pub use room_files::RoomFilesCopy;
pub use room_status::RoomStatusCopy;
use room_status::Status;
pub use screen_share::ScreenShareCopy;
pub use settings::{
    AvatarCopy, BackupCopy, GameActivityCopy, InterfaceCopy, NetworkCopy, NotificationCopy,
    RetentionCopy, SettingsCopy, SettingsSetup, StatusCopy, StorageCopy, VoiceSettingsCopy,
};

const MAX_VISIBLE_MESSAGES: usize = 240;
const MAX_EVENTS_PER_TICK: usize = 24;
const PENDING_WORK_INTERVAL: Duration = Duration::from_millis(90);
const DEFAULT_WINDOW_WIDTH: f32 = 1380.0;
const DEFAULT_WINDOW_HEIGHT: f32 = 900.0;

pub struct SavedRoom {
    pub id: String,
    pub title: String,
}

#[derive(Clone, Copy)]
pub struct LibraryCopy {
    pub all: &'static str,
    pub favorites: &'static str,
    pub find_room: &'static str,
    pub find_friend: &'static str,
    pub no_rooms_found: &'static str,
    pub no_friends_found: &'static str,
    pub add_favorite: &'static str,
    pub remove_favorite: &'static str,
    pub remove_room: &'static str,
    pub leave_and_remove_room: &'static str,
    pub room_removed: &'static str,
    pub save_failed: &'static str,
}

#[derive(Clone, Copy)]
pub struct MainWindowCopy {
    pub startup_change_failed: &'static str,
    pub overlay: OverlayCopy,
    pub screen_share: ScreenShareCopy,
    pub rooms: &'static str,
    pub room_entry: RoomEntryCopy,
    pub leave: &'static str,
    pub cancel: &'static str,
    pub copy_invite: &'static str,
    pub invite_copied: &'static str,
    pub room_menu: &'static str,
    pub library: LibraryCopy,
    pub channel_list: &'static str,
    pub settings_menu: &'static str,
    pub choose_room: &'static str,
    pub opening: &'static str,
    pub members: fn(usize) -> String,
    pub no_messages: &'static str,
    pub send: &'static str,
    pub composer_placeholder: fn(&str) -> String,
    pub participants_toggle: &'static str,
    pub online: &'static str,
    pub place_call: &'static str,
    pub dismiss_notice: &'static str,
    pub room_attachments_short: &'static str,
    pub room_pins_short: &'static str,
    pub message_deleted: &'static str,
    pub channels: [&'static str; 3],
    pub voice: VoiceCopy,
    pub call: CallCopy,
    pub settings: SettingsCopy,
    pub chat_actions: ChatActionsCopy,
    pub reactions: ReactionCopy,
    pub files: RoomFilesCopy,
    pub contacts: ContactsCopy,
    pub history_search: HistorySearchCopy,
    pub room_status: RoomStatusCopy,
}

pub struct MainWindowSetup {
    #[cfg(feature = "ui-fixture")]
    pub crowded_room_fixture: bool,
    #[cfg(feature = "ui-fixture")]
    pub stream_menu_fixture: bool,
    pub attachment_images: Arc<dyn campfire_application::chat::room_files::AttachmentImages>,
    pub chat_media: Box<dyn campfire_application::chat::media::Library>,
    pub chat_web: Arc<dyn campfire_application::chat::web::ChatWeb>,
    pub tray: Arc<dyn TrayPlatform>,
    pub overlay: campfire_application::profile::preferences::OverlayPreferences,
    pub global_shortcuts: campfire_application::profile::preferences::GlobalShortcuts,
    pub show_call_chat: bool,
    pub overlay_platform: Arc<dyn OverlayPlatform>,
    pub screen_share: campfire_application::screen_share::Preferences,
    pub saved: Vec<SavedRoom>,
    pub unread: Vec<campfire_application::chat::unread::Room>,
    pub library: campfire_application::room::library::Preferences,
    pub geometry: Option<campfire_application::desktop::window_geometry::Geometry>,
    #[cfg(windows)]
    pub native_placement:
        std::sync::Arc<dyn campfire_application::desktop::window_geometry::NativePlacement>,
    pub notice: Option<StartupNotice>,
    pub settings: SettingsSetup,
    pub local_avatar: Option<Avatar>,
    pub participants_visible: bool,
    pub call_streams_only: bool,
    pub notification_publisher: Arc<dyn notifications::Publisher>,
    pub copy_for_language: fn(Language) -> MainWindowCopy,
    pub history_search: Box<dyn HistorySearch>,
}

pub fn run_main_window<
    Workspace: RoomWorkspace
        + ProfileWorkspace
        + VoiceWorkspace
        + ScreenShareWorkspace
        + ContactWorkspace
        + AvatarWorkspace
        + BackupWorkspace
        + NetworkWorkspace
        + NotificationWorkspace
        + RetentionWorkspace
        + 'static,
>(
    workspace: Workspace,
    report_exporter: impl ReportExporter + 'static,
    setup: MainWindowSetup,
    live_frames: Arc<dyn VideoSource>,
    activation: WindowActivation,
    icon: &[u8; 64 * 64 * 4],
) -> iced::Result {
    appearance::configure_system_fonts();
    let window_icon = window::icon::from_rgba(icon.to_vec(), 64, 64).ok();
    let time_zone = jiff::tz::TimeZone::system();
    // Calls share the main window. Only explicit pop-outs and the overlay have their own windows.
    let initial = RefCell::new(Some((workspace, report_exporter, setup)));
    iced::daemon(
        move || {
            let (workspace, report_exporter, setup) = initial
                .borrow_mut()
                .take()
                .expect("Iced initializes the desktop window once");
            let copy = (setup.copy_for_language)(setup.settings.identity.language);
            let away = workspace.session_away();
            #[cfg(feature = "ui-fixture")]
            let crowded_room_fixture = setup.crowded_room_fixture;
            #[cfg(feature = "ui-fixture")]
            let stream_menu_fixture = setup.stream_menu_fixture;
            let (window, opened) = window::open(window_geometry::initial_settings(
                window::Settings {
                    size: iced::Size::new(DEFAULT_WINDOW_WIDTH, DEFAULT_WINDOW_HEIGHT),
                    min_size: Some(iced::Size::new(1000.0, 650.0)),
                    icon: window_icon.clone(),
                    exit_on_close_request: false,
                    ..window::Settings::default()
                },
                setup.geometry,
            ));
            let overlay = game_overlay::Panel::new(
                setup.overlay,
                setup.global_shortcuts,
                setup.show_call_chat,
                setup.overlay_platform,
                setup.settings.interface.scale.factor(),
            );
            let state = MainWindow {
                overlay_events: Events(overlay.event_signal()),
                overlay,
                focused_talk: talk_input::FocusedTalk::default(),
                live_video: crate::live_video::LiveVideo::new(live_frames.clone()),
                stream_window: stream_window::Panel::default(),
                event_signal: Events(workspace.event_signal()),
                workspace,
                copy,
                copy_for_language: setup.copy_for_language,
                activation: activation.clone(),
                tray: SystemTray(setup.tray),
                tray_visibility: Visibility::default(),
                startup_changing: false,
                room: None,
                chat_web: chat_web::Panel::new(setup.chat_web),
                messages: VecDeque::new(),
                timeline: timeline::Timeline::default(),
                pending_jump: None,
                quality_open: false,
                quality: Default::default(),
                profile_card: None,
                unread: setup
                    .unread
                    .into_iter()
                    .map(|room| (room.id.clone(), room))
                    .collect(),
                read_pending: None,
                members: roster::Roster::default(),
                member_avatars: HashMap::new(),
                account_avatar: setup.local_avatar.map(appearance::DisplayAvatar::from),
                time_zone: time_zone.clone(),
                saved: setup.saved,
                library: setup.library,
                layout_preview: None,
                library_pending: false,
                room_search: String::new(),
                geometry: setup.geometry,
                geometry_ready: false,
                geometry_dirty: false,
                geometry_pending: false,
                #[cfg(windows)]
                native_placement: setup.native_placement,
                drafts: room_drafts::Drafts::default(),
                chat_actions: chat_actions::State::default(),
                reactions: reactions::Controls::default(),
                files: room_files::State::default(),
                attachment_images: setup.attachment_images,
                chat_media: chat_media::Panel::default(),
                chat_mentions: chat_mentions::Panel::default(),
                media_library: setup.chat_media,
                hovering_files: None,
                contacts: contacts::Panel::default(),
                history_search: history_search::Panel::new(setup.history_search),
                room_entry: room_entry::Dialog::default(),
                room_management: room_management::Panel::default(),
                clipboard_invitation: None,
                status: setup.notice.map(Status::Startup),
                transition: None,
                sending: false,
                voice: VoiceState::default(),
                voice_pending: false,
                screen_share: screen_share::Panel::new(copy.screen_share, setup.screen_share),
                participant_voice: participant_voice::Panel::default(),
                call_panel: call_panel::Panel::new(setup.call_streams_only),
                menu: None,
                participants_visible: setup.participants_visible,
                window_width: DEFAULT_WINDOW_WIDTH,
                window_height: DEFAULT_WINDOW_HEIGHT,
                focused: true,
                welcome_start: Instant::now(),
                notification_policy: notifications::Policy::default(),
                notification_publisher: setup.notification_publisher,
                window: Some(window),
                close_request: None,
                settings: settings::Panels::new(setup.settings, report_exporter, copy.settings)
                    .with_session_away(away),
            };
            #[cfg(feature = "ui-fixture")]
            let state = if crowded_room_fixture || stream_menu_fixture {
                ui_fixture::crowded_room(state)
            } else {
                state
            };
            #[cfg(feature = "ui-fixture")]
            let state = if stream_menu_fixture {
                ui_fixture::stream_menu(state)
            } else {
                state
            };
            (state, opened.map(Message::MainOpened))
        },
        update,
        window_view,
    )
    .title(|state: &MainWindow<Workspace, _>, id| {
        if state.overlay.id == Some(id) {
            state.copy.overlay.title.into()
        } else if let Some(title) = stream_window::title(state, id) {
            title
        } else {
            "Campfire".into()
        }
    })
    .theme(|state: &MainWindow<Workspace, _>, id| {
        if state.overlay.id == Some(id) {
            state.overlay.theme.clone()
        } else {
            state.settings.theme().clone()
        }
    })
    .scale_factor(|state, id| {
        if state.overlay.id == Some(id) {
            state.overlay.zoom
        } else {
            state.settings.interface_preferences().scale.factor()
        }
    })
    .subscription(subscriptions)
    .run()
}

struct MainWindow<Workspace, Exporter> {
    focused_talk: talk_input::FocusedTalk,
    overlay: game_overlay::Panel,
    overlay_events: Events,
    live_video: crate::live_video::LiveVideo,
    stream_window: stream_window::Panel,
    workspace: Workspace,
    event_signal: Events,
    copy: MainWindowCopy,
    copy_for_language: fn(Language) -> MainWindowCopy,
    activation: WindowActivation,
    room: Option<RoomInfo>,
    chat_web: chat_web::Panel,
    messages: VecDeque<chat::TimelineEntry>,
    timeline: timeline::Timeline,
    pending_jump: Option<timeline::Jump>,
    quality_open: bool,
    quality: campfire_application::voice::quality::Snapshot,
    profile_card: Option<profile_card::Panel>,
    unread: HashMap<String, campfire_application::chat::unread::Room>,
    read_pending: Option<(String, Option<TextChannel>)>,
    members: roster::Roster,
    member_avatars: HashMap<String, appearance::DisplayAvatar>,
    account_avatar: Option<appearance::DisplayAvatar>,
    time_zone: jiff::tz::TimeZone,
    saved: Vec<SavedRoom>,
    library: campfire_application::room::library::Preferences,
    layout_preview: Option<campfire_application::room::library::Layout>,
    library_pending: bool,
    room_search: String,
    geometry: Option<campfire_application::desktop::window_geometry::Geometry>,
    geometry_ready: bool,
    geometry_dirty: bool,
    geometry_pending: bool,
    #[cfg(windows)]
    native_placement: window_geometry::Native,
    drafts: room_drafts::Drafts,
    chat_actions: chat_actions::State,
    reactions: reactions::Controls,
    files: room_files::State,
    hovering_files: Option<window::Id>,
    attachment_images: Arc<dyn campfire_application::chat::room_files::AttachmentImages>,
    chat_media: chat_media::Panel,
    chat_mentions: chat_mentions::Panel,
    media_library: Box<dyn campfire_application::chat::media::Library>,
    contacts: contacts::Panel,
    history_search: history_search::Panel,
    room_entry: room_entry::Dialog,
    room_management: room_management::Panel,
    clipboard_invitation: Option<String>,
    status: Option<Status>,
    transition: Option<RoomTransition>,
    sending: bool,
    voice: VoiceState,
    voice_pending: bool,
    screen_share: screen_share::Panel,
    participant_voice: participant_voice::Panel,
    call_panel: call_panel::Panel,
    menu: Option<navigation::Menu>,
    participants_visible: bool,
    window_width: f32,
    window_height: f32,
    focused: bool,
    welcome_start: Instant,
    notification_policy: notifications::Policy,
    notification_publisher: Arc<dyn notifications::Publisher>,
    window: Option<window::Id>,
    tray: SystemTray,
    tray_visibility: Visibility,
    startup_changing: bool,
    close_request: Option<window::Id>,
    settings: settings::Panels<Exporter>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RoomTransition {
    Opening,
    Leaving,
}

fn channel_index(channel: TextChannel) -> usize {
    match channel {
        TextChannel::General => 0,
        TextChannel::Games => 1,
        TextChannel::Media => 2,
    }
}
