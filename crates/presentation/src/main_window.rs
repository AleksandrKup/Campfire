use crate::system_tray::{SystemTray, Visibility};
use crate::{VoiceCopy, WindowActivation, WindowActivationEvent};
use campfire_application::profile::preferences::{Appearance, ShortcutAction, ShortcutBinding};
use campfire_application::{
    build_information::ReportExporter,
    calls::{self as call_workspace, Request as CallRequest},
    chat::history_search::{HistorySearch, Scope, SearchRoom},
    chat::room_files::Destination as FileDestination,
    contacts::{RoomParticipant, Workspace as ContactWorkspace},
    desktop::{TrayEvent, TrayPlatform},
    history::retention::{Event as RetentionEvent, Workspace as RetentionWorkspace},
    live_video::VideoSource,
    network_settings::Workspace as NetworkWorkspace,
    notifications::{self, Workspace as NotificationWorkspace},
    profile::{
        Avatar, Language, StartupNotice, Workspace as ProfileWorkspace,
        avatar_settings::Workspace as AvatarWorkspace, backup::Workspace as BackupWorkspace,
    },
    room::{
        RoomError, RoomEvent, RoomInfo, RoomRequest, RoomWorkspace, TextChannel, VoiceRequest,
        VoiceState, notice::Notice,
    },
    screen_share::Workspace as ScreenShareWorkspace,
    session::{EventSignal, QueueUnavailable},
    voice::settings::Workspace as VoiceWorkspace,
};
use iced::{
    Element, Length, Subscription, Task, clipboard,
    futures::stream,
    time,
    widget::{Id, button, column, container, row, stack, text},
    window,
};
use std::{
    cell::RefCell,
    collections::{HashMap, VecDeque},
    hash::{Hash, Hasher},
    sync::Arc,
    time::{Duration, Instant},
};

pub(crate) mod appearance;
mod call_panel;
mod chat;
mod chat_actions;
mod chat_media;
mod chat_mentions;
mod chat_web;
mod contacts;
mod game_overlay;
mod history_search;
mod local_shortcuts;
mod navigation;
mod panel_focus;
mod participant_voice;
mod profile_card;
mod quality;
mod reactions;
mod room_drafts;
mod room_entry;
mod room_files;
mod room_management;
mod room_status;

mod screen_share;
mod settings;
mod sidebar_resize;
mod stream_window;
mod talk_input;
mod timeline;
#[cfg(feature = "ui-fixture")]
mod ui_fixture;
mod welcome_fire;
mod window_geometry;
mod workspace_layer;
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
            #[cfg(feature = "ui-fixture")]
            let crowded_room_fixture = setup.crowded_room_fixture;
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
                members: Vec::new(),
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
                welcome_frame: 0.0,
                welcome_start: Instant::now(),
                notification_policy: notifications::Policy::default(),
                notification_publisher: setup.notification_publisher,
                window: Some(window),
                close_request: None,
                settings: settings::Panels::new(setup.settings, report_exporter, copy.settings),
            };
            #[cfg(feature = "ui-fixture")]
            let state = if crowded_room_fixture {
                ui_fixture::crowded_room(state)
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
    members: Vec<RoomParticipant>,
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
    welcome_frame: f32,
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

impl<Workspace: RoomWorkspace, Exporter> MainWindow<Workspace, Exporter> {
    fn sync_desktop_palette(&self, previous: Appearance) -> Task<Message> {
        if self.settings.interface_preferences().appearance == previous {
            return Task::none();
        }
        let palette = appearance::desktop_palette(self.settings.theme());
        Task::batch(
            self.window
                .into_iter()
                .chain(self.stream_window.window())
                .map(|id| self.tray.apply_palette(id, palette)),
        )
    }

    fn close_when_idle(&mut self) -> Task<Message> {
        if !self.settings.is_writing()
            && !self.overlay.needs_poll()
            && !self.startup_changing
            && !self.library_pending
            && !self.geometry_pending
            && !self.sending
            && !self.chat_actions.is_busy()
            && !self.reactions.is_busy()
            && !self.files.is_sending()
            && !self.call_panel.layout_pending
            && self.close_request.is_some()
            && self.drafts.flush(&mut self.workspace, true) != Err(QueueUnavailable::Full)
        {
            self.close_request = None;
            self.chat_web.close();
            return iced::exit();
        }
        Task::none()
    }

    fn capture_geometry(&mut self, id: window::Id) -> Task<Message> {
        if !self.geometry_ready
            || self.geometry_pending
            || self.tray_visibility.is_hidden()
            || self.call_panel.grid.is_fullscreen()
        {
            return Task::none();
        }
        self.geometry_pending = true;
        window_geometry::capture(
            id,
            #[cfg(windows)]
            self.native_placement.clone(),
            #[cfg(not(windows))]
            self.geometry,
        )
        .map(Message::GeometryObserved)
    }

    fn restore_main(&mut self) -> Task<Message> {
        let Some(id) = self.window else {
            return Task::none();
        };
        let show = if self.tray_visibility.restored() {
            self.apply_main_mode(self.call_panel.grid.is_fullscreen())
        } else {
            Task::none()
        };
        show.chain(WindowActivation::restore(id))
    }

    fn can_change_room(&self) -> bool {
        self.transition.is_none()
            && !self.library_pending
            && !self.sending
            && !self.voice_pending
            && !self.chat_actions.is_busy()
            && !self.reactions.is_busy()
            && !self.files.is_sending()
    }

    fn preferred_layout(&self) -> campfire_application::room::library::Layout {
        self.layout_preview.unwrap_or(self.library.layout)
    }

    fn channels_width(&self) -> f32 {
        let width = self.window_width / self.settings.interface_preferences().scale.factor();
        let extra_space = if self.quality_open {
            245.0
        } else if self.participants_visible {
            160.0
        } else {
            0.0
        };
        let maximum = (width - navigation::RAIL_WIDTH - extra_space - 360.0).clamp(190.0, 420.0);
        f32::from(self.preferred_layout().channels).min(maximum)
    }

    fn members_width(&self) -> f32 {
        let width = self.window_width / self.settings.interface_preferences().scale.factor();
        let maximum =
            (width - navigation::RAIL_WIDTH - self.channels_width() - 355.0).clamp(160.0, 360.0);
        f32::from(self.preferred_layout().members).min(maximum)
    }

    fn quality_width(&self) -> f32 {
        let width = self.window_width / self.settings.interface_preferences().scale.factor();
        (width - navigation::RAIL_WIDTH - self.channels_width() - 318.0).clamp(245.0, 420.0)
    }

    fn select_channel(&mut self, channel: TextChannel) {
        self.call_panel.voice_page = false;
        if self.drafts.channel() != channel {
            self.timeline.clear();
            self.chat_actions.clear_reply();
            self.chat_media.clear_selection();
            self.chat_mentions.close();
            self.drafts.select(channel);
            if let Some(room) = &self.room {
                self.files.set_destination(Some(FileDestination {
                    room_id: room.id.clone(),
                    session_id: room.session_id,
                    channel,
                }));
            }
        }
    }

    fn go_to_message(&mut self, jump: timeline::Jump) {
        if self.room.as_ref().is_some_and(|room| room.id == jump.room) {
            self.contacts.close_page();
            self.overlay.reveal_chat();
            self.select_channel(jump.channel);
            timeline::jump(self, jump.target, jump.channel);
        } else if self.can_change_room() && self.saved.iter().any(|room| room.id == jump.room) {
            self.open(RoomRequest::Saved(jump.room.clone()));
            if self.transition == Some(RoomTransition::Opening) {
                self.pending_jump = Some(jump);
            }
        } else {
            self.status = Some(crate::localization::tr!(timeline_unavailable).into());
        }
    }

    fn mark_read(&mut self, room: String, channel: Option<TextChannel>) {
        let selection = (room, channel);
        if self.read_pending.as_ref() != Some(&selection)
            && self
                .workspace
                .mark_read(selection.0.clone(), selection.1)
                .is_ok()
        {
            self.read_pending = Some(selection);
        }
    }

    fn mark_visible_chat(&mut self) {
        if !self.focused
            || self.tray_visibility.is_hidden()
            || !self.room_input_available()
            || self.transition.is_some()
            || !self.call_chat_visible()
            || self.history_search.is_open()
            || self.chat_media.is_open()
            || !self.timeline.window_visible_at_bottom()
        {
            return;
        }
        let channel = self.drafts.channel();
        if let Some(room) = self.room.as_ref().filter(|room| !room.private_call)
            && self
                .unread
                .get(&room.id)
                .is_some_and(|unread| unread.channel(channel).count != 0)
        {
            self.mark_read(room.id.clone(), Some(channel));
        }
    }

    fn room_input_available(&self) -> bool {
        self.call_panel.snapshot.incoming.is_none()
            && !self.chat_web.is_open()
            && !self.room_entry.is_open()
            && !self.room_management.open
            && self.profile_card.is_none()
            && self.call_panel.selection.is_none()
            && self.call_panel.tile_menu.is_none()
            && !self.call_panel.missed_open
            && !self.participant_voice.is_open()
            && self.panels_are_closed()
            && !self.chat_actions.dialog_open()
            && !self.files.dialog_open()
    }

    fn accepts_dropped_files(&self, id: window::Id) -> bool {
        self.window == Some(id)
            && self.room.is_some()
            && self.call_chat_visible()
            && self.transition.is_none()
            && self.panels_are_closed()
            && !self.room_entry.is_open()
            && !self.room_management.open
            && self.profile_card.is_none()
            && !self.chat_web.is_open()
            && self.call_panel.selection.is_none()
            && !self.chat_actions.dialog_open()
            && self.files.accepts_drop()
    }

    fn panels_are_closed(&self) -> bool {
        !self.settings.is_open() && !self.contacts.is_open() && !self.screen_share.dialog_open()
    }

    fn history_search_placement(&self) -> Option<history_search::Placement> {
        self.history_search.is_open().then(|| {
            let width = self.window_width / self.settings.interface_preferences().scale.factor();
            history_search::Placement::for_workspace(
                width
                    - navigation::RAIL_WIDTH
                    - self.channels_width()
                    - 2.0 * navigation::DIVIDER_WIDTH,
            )
        })
    }

    fn open_history(&mut self, all_rooms: bool) -> Task<Message> {
        self.quality_open = false;
        let scope = if all_rooms {
            Scope::All(
                self.saved
                    .iter()
                    .map(|room| SearchRoom {
                        id: room.id.clone(),
                        name: room.title.clone(),
                    })
                    .collect(),
            )
        } else if let Some(room) = &self.room {
            Scope::Room(SearchRoom {
                id: room.id.clone(),
                name: room.title.clone(),
            })
        } else {
            return Task::none();
        };
        if !all_rooms {
            self.overlay.reveal_chat();
        }
        self.history_search.open(scope).map(Message::HistorySearch)
    }

    fn request_call(&mut self, request: CallRequest) -> bool {
        let switching_room = matches!(
            request,
            CallRequest::CallContacts(_) | CallRequest::Answer { accept: true, .. }
        );
        let result = if switching_room {
            self.drafts
                .flush(&mut self.workspace, true)
                .and_then(|()| self.workspace.call(request))
        } else {
            self.workspace.call(request)
        };
        if let Err(error) = result {
            self.report_call_error(call_workspace::Error::Queue(error));
            return false;
        }
        true
    }

    fn report_call_error(&mut self, error: call_workspace::Error) {
        self.status = Some((self.copy.call.error)(error).into());
    }

    fn request_call_layout(&mut self, request: campfire_application::room::layout::Request) {
        if self.call_panel.layout_pending {
            return;
        }
        match self.workspace.call(CallRequest::Layout(request)) {
            Ok(()) => self.call_panel.layout_pending = true,
            Err(error) => self
                .report_call_layout_error(campfire_application::room::layout::Error::Queue(error)),
        }
    }

    fn report_call_layout_error(&mut self, error: campfire_application::room::layout::Error) {
        self.status = Some((self.copy.call.layout_error)(error).into());
    }

    fn open(&mut self, request: RoomRequest) {
        let result = self
            .drafts
            .flush(&mut self.workspace, true)
            .map_err(RoomError::Queue)
            .and_then(|()| self.workspace.open(request));
        match result {
            Ok(()) => {
                self.transition = Some(RoomTransition::Opening);
                self.status = Status::notice(Notice::Connecting, self.copy.room_status);
            }
            Err(error) => self.show_open_error(error),
        }
    }

    fn show_open_error(&mut self, error: RoomError) {
        let message = Status::error(error, self.copy.room_status);
        if self.room_entry.is_open() {
            self.status = None;
            self.room_entry.show_error(message);
        } else {
            self.status = Some(message);
        }
    }

    fn leave(&mut self) {
        let result = self
            .drafts
            .flush(&mut self.workspace, true)
            .map_err(RoomError::Queue)
            .and_then(|()| self.workspace.leave());
        match result {
            Ok(()) => {
                self.transition = Some(RoomTransition::Leaving);
                self.room_entry.dismiss();
            }
            Err(error) => self.show_open_error(error),
        }
    }

    fn apply_room_event(&mut self, event: RoomEvent) -> Option<notifications::Delivery> {
        if self.transition == Some(RoomTransition::Leaving)
            && !matches!(
                event,
                RoomEvent::Left
                    | RoomEvent::Library(_)
                    | RoomEvent::Unread(_)
                    | RoomEvent::GameActivity(_)
                    | RoomEvent::NetworkSettings(_)
                    | RoomEvent::NotificationsChanged(_)
                    | RoomEvent::HistoryRetention(_)
                    | RoomEvent::Updates(_)
                    | RoomEvent::Attention(_)
                    | RoomEvent::Call(_)
            )
        {
            return None;
        }
        match event {
            RoomEvent::ResumingAdmission => {
                if self.room.is_none() && self.transition.is_none() {
                    self.transition = Some(RoomTransition::Opening);
                    self.status = Status::notice(Notice::Connecting, self.copy.room_status);
                }
            }
            RoomEvent::Management(snapshot) => {
                if self
                    .room
                    .as_ref()
                    .is_some_and(|room| room.session_id == snapshot.session)
                {
                    self.room_management.snapshot = Some(snapshot);
                }
            }
            RoomEvent::ManagementFailed(error) => {
                self.room_management.error = Some(error);
                if !self.room_management.open {
                    self.status = Some(crate::localization::tr!(room_policy_unavailable).into());
                }
            }
            RoomEvent::InvitationCopied(invite) => {
                self.room_management.error = None;
                self.clipboard_invitation = Some(invite);
                self.status = Some(self.copy.invite_copied.into());
            }
            RoomEvent::GameActivity(title) => self.settings.set_playing_game(title),
            RoomEvent::ProfileFingerprints(fingerprints) => {
                if let Some(panel) = self
                    .profile_card
                    .as_mut()
                    .filter(|panel| panel.peer == fingerprints.peer)
                {
                    panel.fingerprints = Some(fingerprints);
                }
            }
            RoomEvent::VoiceQuality { session, snapshot } => {
                if self
                    .room
                    .as_ref()
                    .is_some_and(|room| room.session_id == session)
                {
                    self.quality = snapshot;
                }
            }
            RoomEvent::Unread(room) => {
                if self
                    .read_pending
                    .as_ref()
                    .is_some_and(|(id, _)| id == &room.id)
                {
                    self.read_pending = None;
                }
                self.unread.insert(room.id.clone(), room);
            }
            RoomEvent::Library(result) => {
                self.library_pending = false;
                let completed_layout = self.layout_preview.take().is_some();
                match result {
                    Ok(change) => {
                        self.library = change.preferences;
                        if let Some(removed) = change.removed_room {
                            self.saved.retain(|room| room.id != removed);
                            self.unread.remove(&removed);
                            self.status = Some(self.copy.library.room_removed.into());
                        }
                    }
                    Err(_) => {
                        if self.transition == Some(RoomTransition::Leaving) {
                            self.transition = None;
                        }
                        self.status = Some(self.copy.library.save_failed.into());
                    }
                }
                if completed_layout {
                    self.participants_visible = self.library.layout.show_members;
                }
            }
            RoomEvent::Opened {
                mut room,
                history,
                drafts,
            } => {
                self.timeline.clear();
                self.room_management = room_management::Panel::default();
                self.quality_open = false;
                self.quality = Default::default();
                self.profile_card = None;
                self.chat_media.reset();
                self.chat_mentions.close();
                self.history_search.room_changed(Some(&room.id));
                if room.private_call {
                    room.title = self.copy.call.private_call.into();
                } else if let Some(saved) = self.saved.iter_mut().find(|saved| saved.id == room.id)
                {
                    saved.title.clone_from(&room.title);
                } else {
                    self.saved.push(SavedRoom {
                        id: room.id.clone(),
                        title: room.title.clone(),
                    });
                }
                let count = history.len().saturating_sub(MAX_VISIBLE_MESSAGES);
                self.messages = history
                    .into_iter()
                    .skip(count)
                    .map(|message| chat::TimelineEntry::new(message, &self.time_zone, &[]))
                    .collect();
                self.drafts.restore(room.id.clone(), drafts);
                self.chat_actions = chat_actions::State::new(room.can_manage_shared_pins);
                self.reactions = reactions::Controls::default();
                self.files.set_destination(Some(FileDestination {
                    room_id: room.id.clone(),
                    session_id: room.session_id,
                    channel: self.drafts.channel(),
                }));
                self.members.clear();
                self.member_avatars.clear();
                self.reset_room_call_state();
                self.room_entry.dismiss();
                self.room = Some(room);
                self.transition = None;
                self.status = None;
                if let Some(jump) = self.pending_jump.take() {
                    self.go_to_message(jump);
                }
            }
            RoomEvent::Invitation(invitation) => {
                if let Some(room) = &mut self.room {
                    room.invitation = Some(invitation);
                }
            }
            RoomEvent::Members(mut members) => {
                if let Some(local) = members.iter_mut().find(|member| member.local) {
                    local.sync_local_voice(self.voice);
                }
                if let Some(peer) = self
                    .profile_card
                    .as_ref()
                    .and_then(|panel| panel.peer.as_ref())
                    && !members.iter().any(|member| &member.id == peer)
                {
                    self.profile_card = None;
                }
                if self.members.len() != members.len()
                    || self.members.iter().zip(&members).any(|(before, after)| {
                        before.id != after.id
                            || before.name != after.name
                            || before.local != after.local
                    })
                {
                    for entry in &mut self.messages {
                        entry.refresh_mentions(&members);
                    }
                    for entry in self.timeline.rows_mut() {
                        entry.refresh_mentions(&members);
                    }
                }
                let mut previous = std::mem::take(&mut self.member_avatars);
                let mut images = HashMap::with_capacity(previous.len());
                for member in &mut members {
                    if let Some(avatar) = member.avatar.take() {
                        let image = previous
                            .remove(&member.id)
                            .filter(|image| image.same_source(&avatar))
                            .or_else(|| {
                                self.account_avatar
                                    .as_ref()
                                    .filter(|image| image.same_source(&avatar))
                                    .cloned()
                            })
                            .unwrap_or_else(|| avatar.into());
                        images.insert(member.id.clone(), image);
                    }
                }
                self.member_avatars = images;
                self.members = members;
            }
            RoomEvent::MemberActivity { peer, activity } => {
                if let Some(member) = self.members.iter_mut().find(|member| member.id == peer) {
                    member.apply_activity(activity, self.voice);
                }
            }
            RoomEvent::Message(message) => {
                if message.deleted {
                    self.files.deleted(&message);
                }
                self.chat_actions.message_changed(&message);
                let previous = self.messages.iter_mut().find(|entry| {
                    entry.message.author_id == message.author_id && entry.message.id == message.id
                });
                self.timeline.apply_live(
                    &message,
                    &self.time_zone,
                    &self.members,
                    previous.is_none(),
                );
                if let Some(previous) = previous {
                    previous.replace(message, &self.time_zone, &self.members);
                } else {
                    if self.messages.len() == MAX_VISIBLE_MESSAGES {
                        self.messages.pop_front();
                    }
                    self.messages.push_back(chat::TimelineEntry::new(
                        message,
                        &self.time_zone,
                        &self.members,
                    ));
                }
            }
            RoomEvent::Timeline { request, result } => {
                self.timeline
                    .apply(request, result, &self.time_zone, &self.members);
            }
            RoomEvent::NetworkSettings(event) => self.settings.apply_network(event),
            RoomEvent::NotificationsChanged(event) => {
                self.settings.apply_notifications(event);
                if matches!(event, notifications::Event::Saved(_)) {
                    return self.notification_policy.dismiss();
                }
            }
            RoomEvent::HistoryRetention(event) => {
                if let RetentionEvent::ArchiveChanged { room_id } = &event {
                    self.history_search.archive_changed(room_id);
                    if self.room.as_ref().is_some_and(|room| &room.id == room_id) {
                        self.timeline.clear();
                    }
                }
                self.settings.apply_retention(event);
            }
            RoomEvent::Call(call_workspace::Event::Changed(snapshot)) => {
                if snapshot.incoming.is_some() && self.call_panel.snapshot.incoming.is_none() {
                    self.chat_web.close();
                }
                self.call_panel.snapshot = snapshot;
            }
            RoomEvent::Call(call_workspace::Event::Failed(error)) => self.report_call_error(error),
            RoomEvent::Call(call_workspace::Event::Ended(reason)) => {
                if self.voice.channel.is_none() {
                    self.call_panel.reset_stage();
                }
                self.status = Some((self.copy.call.ended)(reason).into())
            }
            RoomEvent::Call(call_workspace::Event::Missed(calls)) => {
                self.call_panel.missed = Some(calls)
            }
            RoomEvent::Call(call_workspace::Event::Layout(event)) => {
                use campfire_application::room::layout::Event;
                self.call_panel.layout_pending = false;
                match event {
                    Event::Room { session, layout } => {
                        if let Some(room) =
                            self.room.as_mut().filter(|room| room.session_id == session)
                        {
                            room.call_layout = layout;
                        }
                    }
                    Event::StreamsOnly(enabled) => self.call_panel.streams_only = enabled,
                    Event::Failed(error) => self.report_call_layout_error(error),
                }
            }
            RoomEvent::Updates(snapshot) => {
                if snapshot.status == campfire_application::updates::Status::InstallerStarted {
                    self.close_request = self.window;
                }
                self.settings.apply_update(snapshot);
            }
            RoomEvent::Attention(attention) => {
                let visible = match attention.origin {
                    notifications::Origin::Room(channel) => {
                        self.call_chat_visible()
                            && self.room_input_available()
                            && self.drafts.channel() == channel
                    }
                    notifications::Origin::Direct(contact) => {
                        self.contacts.shows_conversation(&contact)
                    }
                    notifications::Origin::Call => true,
                    notifications::Origin::FriendOnline => false,
                };
                let preferences = self.settings.notification_preferences().desktop;
                if self.focused
                    && attention.origin == notifications::Origin::Call
                    && preferences.enabled
                    && preferences.calls
                    && self.settings.allows_notifications()
                {
                    self.status = Some(
                        (self.copy.settings.notifications.generic)(notifications::Kind::Call)
                            .into(),
                    );
                }
                return self.notification_policy.show(
                    preferences,
                    attention,
                    (self.focused && visible) || !self.settings.allows_notifications(),
                    self.copy.settings.notifications.generic,
                    Instant::now(),
                );
            }
            RoomEvent::Status(status) => {
                self.status = Status::notice(status, self.copy.room_status)
            }
            RoomEvent::OpenFailed(error) => {
                self.pending_jump = None;
                self.transition = None;
                self.show_open_error(error);
            }
            RoomEvent::Left => {
                self.clear_room();
                self.transition = None;
                self.status = None;
            }
            RoomEvent::Closed(error) => {
                self.clear_room();
                if self.transition == Some(RoomTransition::Opening) {
                    self.show_open_error(error);
                } else {
                    self.status = Some(Status::error(error, self.copy.room_status));
                }
                self.transition = None;
            }
            RoomEvent::VoiceChanged(voice) => {
                self.voice_pending = false;
                if self.voice.channel != voice.channel {
                    self.call_panel.voice_page = voice.channel.is_some();
                    if let Some(channel) = voice.channel {
                        if let Some(room) = &mut self.room {
                            room.selected_voice_channel = channel;
                        }
                        self.contacts.close_page();
                    } else {
                        self.call_panel.reset_stage();
                    }
                }
                self.set_confirmed_voice(voice);
                self.status = None;
            }
            RoomEvent::ScreenShare { session, event } => {
                if self
                    .room
                    .as_ref()
                    .is_some_and(|room| room.session_id == session)
                {
                    use campfire_application::screen_share::Event;
                    if let Event::MonitorFailed { peer, .. } | Event::MonitorStopped(peer) = &event
                    {
                        self.stream_window.monitor_ended(session, peer);
                    }
                    self.screen_share.apply(event);
                }
            }
            RoomEvent::PeerVoiceGain { session, result } => {
                if self
                    .room
                    .as_ref()
                    .is_some_and(|room| room.session_id == session)
                {
                    self.participant_voice.apply(&mut self.members, result);
                }
            }
            RoomEvent::VoiceFailed { error, state } => {
                self.voice_pending = false;
                if self.voice.channel.is_some() && state.channel.is_none() {
                    self.call_panel.reset_stage();
                }
                self.set_confirmed_voice(state);
                self.status = Some(Status::error(error, self.copy.room_status));
            }
            RoomEvent::ChatAction(result) => self.chat_actions.complete(result),
            RoomEvent::SharedPins(pins) => self.chat_actions.shared_pins_changed(pins),
            RoomEvent::Reactions(update) => {
                if let Some(message) = self
                    .timeline
                    .rows_mut()
                    .map(|entry| &mut entry.message)
                    .find(|message| update.target.matches(message))
                {
                    message.reactions = update.summary.clone();
                }
                if let Some(message) = self
                    .messages
                    .iter_mut()
                    .map(|entry| &mut entry.message)
                    .find(|message| update.target.matches(message))
                {
                    message.reactions = update.summary;
                }
                self.reactions.finished(update.local);
            }
            RoomEvent::ReactionFailed { error, local } => self.reactions.failed(error, local),
            RoomEvent::Files(event) => self.files.apply(event),
            RoomEvent::SendAccepted => {
                self.drafts.edit(String::new());
                self.chat_mentions.close();
                self.chat_actions.clear_reply();
                self.chat_media.clear_selection();
                self.sending = false;
            }
            RoomEvent::SendFailed(error) => {
                self.sending = false;
                self.status = Some(Status::error(error, self.copy.room_status));
            }
        }
        None
    }

    fn deliver_notification(&self, delivery: Option<notifications::Delivery>) -> Task<Message> {
        delivery.map_or_else(Task::none, |delivery| {
            Task::future(self.notification_publisher.clone().deliver(delivery)).discard()
        })
    }

    fn clear_room(&mut self) {
        self.pending_jump = None;
        self.timeline.clear();
        self.room_management = room_management::Panel::default();
        self.quality_open = false;
        self.quality = Default::default();
        self.profile_card = None;
        self.room = None;
        self.history_search.room_changed(None);
        self.members.clear();
        self.member_avatars.clear();
        self.messages.clear();
        self.chat_media.reset();
        self.chat_mentions.close();
        self.chat_actions = chat_actions::State::default();
        self.reactions = reactions::Controls::default();
        self.files.set_destination(None);
        self.sending = false;
        self.reset_room_call_state();
    }

    fn set_confirmed_voice(&mut self, voice: VoiceState) {
        self.voice = voice;
        if let Some(local) = self.members.iter_mut().find(|member| member.local) {
            local.sync_local_voice(voice);
        }
    }

    fn reset_room_call_state(&mut self) {
        self.voice.channel = None;
        self.voice_pending = false;
        self.call_panel.selection = None;
        self.call_panel.reset_stage();
        self.screen_share.reset();
        self.participant_voice.close();
    }

    fn call_stage_active(&self) -> bool {
        self.room.is_some()
            && (self.call_panel.voice_page
                || self.voice.channel.is_some()
                || self.screen_share.is_sharing()
                || self.screen_share.has_watchers()
                || self
                    .members
                    .iter()
                    .any(|member| member.sharing || member.voice_channel.is_some()))
    }

    fn selected_voice_channel(&self) -> campfire_application::room::VoiceChannel {
        self.voice.channel.unwrap_or_else(|| {
            self.room
                .as_ref()
                .map_or_else(Default::default, |room| room.selected_voice_channel)
        })
    }

    fn notice_text(&self) -> Option<&str> {
        self.screen_share
            .notice()
            .or_else(|| self.status.as_ref().map(Status::text))
    }

    fn call_grid_height(&self) -> f32 {
        let scale = self.settings.interface_preferences().scale.factor();
        let notice_height = if self.notice_text().is_some() {
            35.0
        } else {
            0.0
        };
        let banner_height = if self.settings.update_banner().is_some() {
            35.0
        } else {
            0.0
        };
        let available = self.window_height / scale - 58.0 - notice_height - banner_height - 26.0;
        self.call_panel
            .inline_height
            .unwrap_or_else(|| (available * 0.52).clamp(190.0, 480.0))
            .clamp(100.0, (available - 190.0).max(100.0))
    }

    fn call_chat_visible(&self) -> bool {
        !self.call_panel.grid.is_fullscreen()
            && (self.overlay.show_call_chat || !self.call_stage_active())
    }

    fn animate_welcome(&self) -> bool {
        self.focused
            && self.room.is_none()
            && self.transition.is_none()
            && !self.tray_visibility.is_hidden()
            && self.close_request.is_none()
            && self.room_input_available()
            && !self.settings.interface_preferences().reduced_motion
    }

    fn call_fullscreen(&mut self, action: crate::calls::Message<'_>) -> Task<Message> {
        let Some(effect) = self.call_panel.grid.update(action) else {
            return Task::none();
        };
        if effect.enabled {
            self.call_panel.reveal_toolbar();
        } else {
            self.call_panel.clear_toolbar();
        }
        self.apply_main_mode(effect.enabled)
    }

    fn apply_main_mode(&self, fullscreen: bool) -> Task<Message> {
        self.window.map_or_else(Task::none, |id| {
            window::set_mode(
                id,
                if fullscreen {
                    window::Mode::Fullscreen
                } else {
                    window::Mode::Windowed
                },
            )
        })
    }

    fn request_voice(&mut self, request: VoiceRequest) {
        if matches!(request, VoiceRequest::Join(channel) if self.voice.channel == Some(channel)) {
            self.call_panel.voice_page = true;
            return;
        }
        match self.workspace.voice(request) {
            Ok(()) => self.voice_pending = true,
            Err(error) => self.status = Some(Status::error(error, self.copy.room_status)),
        }
    }

    fn can_edit_composer(&self) -> bool {
        self.room_input_available()
            && self.call_chat_visible()
            && self.room.is_some()
            && self.transition.is_none()
            && !self.sending
    }

    fn can_send(&self) -> bool {
        self.can_edit_composer()
            && (!self.drafts.text().trim().is_empty() || self.chat_media.has_selection())
    }
}

#[derive(Clone, Debug)]
enum Message {
    WelcomeFrame(Instant),
    ChatWeb(chat_web::Action),
    ChatMedia(chat_media::Message),
    ChatMentions(chat_mentions::Message),
    Overlay(game_overlay::Action),
    ShortcutKey(window::Id, iced::keyboard::Event),
    TalkInput(
        campfire_application::profile::preferences::TalkShortcut,
        talk_input::Input,
    ),
    #[cfg(windows)]
    VideoWindow(window::Id, Option<isize>),
    ScreenShare(screen_share::Message),
    ParticipantVoice(participant_voice::Message),
    RoomEntry(room_entry::Message),
    Settings(settings::Message),
    ChatActions(chat_actions::Message),
    Reactions(reactions::Message),
    Files(room_files::Message),
    DropHover(window::Id, bool),
    DropFile(window::Id, std::path::PathBuf),
    Contacts(contacts::Message),
    OpenHistory {
        all_rooms: bool,
    },
    LocalShortcut(window::Id, local_shortcuts::Action, ShortcutBinding),
    DismissHistory(window::Id),
    HistorySearch(history_search::Message),
    OpenSaved(String),
    RoomSearch(String),
    Library(campfire_application::room::library::Request),
    Leave,
    Channel(TextChannel),
    TimelineScroll(iced::widget::scrollable::Viewport),
    TimelinePosition(u64, Option<f32>),
    MarkChatRead(String, Option<TextChannel>),
    TimelineLatest,
    JumpToChat(timeline::Jump),
    Draft(String),
    Send,
    CopyInvitation,
    RoomManagement(room_management::Action),
    OpenQuality,
    CloseQuality,
    OpenProfileCard(Option<String>),
    CloseProfileCard,
    CopyFingerprint(String),
    ToggleMenu(navigation::Menu),
    DismissMenu,
    ToggleParticipants,
    ResizeSidebar(sidebar_resize::Side, f32),
    SaveSidebar,
    DismissStatus,
    Voice(VoiceRequest),
    CallVoice(VoiceRequest),
    Call(CallRequest),
    ChooseCall,
    CallSelection(call_panel::selection::Action),
    CallStreamsOnly(bool),
    CallStage(call_panel::stage::Action),
    OpenStreamWindow(String),
    CloseMissedCalls,
    CallFullscreen,
    CallGridActivity(window::Id),
    CallGridPointer(bool),
    CallStageResize(f32),
    CallGridIdle(Instant),
    ReturnToChat,
    CallEscape(window::Id),
    EventsReady,
    Tick,
    GeometryReady,
    GeometryTick,
    GeometryObserved(Option<campfire_application::desktop::window_geometry::Geometry>),
    WindowResized(window::Id, iced::Size),
    WindowFocused(window::Id, bool),
    CloseRequested(window::Id),
    Activation(WindowActivationEvent),
    MainOpened(window::Id),
    Tray(TrayEvent),
    TrayCanHide(bool),
    StartupChanged(Result<(), ()>),
}

impl Message {
    fn dismisses_menu(&self) -> bool {
        !matches!(
            self,
            Self::TalkInput(..)
                | Self::WelcomeFrame(_)
                | Self::ChatWeb(..)
                | Self::Contacts(contacts::Message::Web(..))
                | Self::Overlay(..)
                | Self::ShortcutKey(..)
                | Self::LocalShortcut(..)
                | Self::ToggleMenu(_)
                | Self::EventsReady
                | Self::Tick
                | Self::GeometryReady
                | Self::GeometryTick
                | Self::GeometryObserved(_)
                | Self::RoomSearch(_)
                | Self::ResizeSidebar(..)
                | Self::SaveSidebar
                | Self::Library(_)
                | Self::Contacts(contacts::Message::Search(_) | contacts::Message::Library(_))
                | Self::CallGridActivity(..)
                | Self::CallGridPointer(..)
                | Self::CallGridIdle(..)
                | Self::CallStageResize(..)
                | Self::WindowResized(..)
                | Self::WindowFocused(..)
                | Self::TimelineScroll(..)
                | Self::TimelinePosition(..)
                | Self::Activation(_)
                | Self::MainOpened(_)
                | Self::Tray(_)
                | Self::TrayCanHide(_)
                | Self::StartupChanged(_)
        )
    }
}

fn channel_index(channel: TextChannel) -> usize {
    match channel {
        TextChannel::General => 0,
        TextChannel::Games => 1,
        TextChannel::Media => 2,
    }
}

#[derive(Clone)]
struct Events(Arc<dyn EventSignal>);

impl Hash for Events {
    fn hash<H: Hasher>(&self, hasher: &mut H) {
        Arc::as_ptr(&self.0).hash(hasher);
    }
}

fn subscriptions<Workspace: RoomWorkspace, Exporter>(
    state: &MainWindow<Workspace, Exporter>,
) -> Subscription<Message> {
    let pending_work = state.settings.needs_poll()
        || state.overlay.needs_poll()
        || state.history_search.is_busy()
        || state.chat_actions.needs_pin_refresh()
        || state.screen_share.needs_poll()
        || state.close_request.is_some();
    let fullscreen = state.call_panel.grid.is_fullscreen();
    Subscription::batch([
        if state.animate_welcome() {
            time::every(Duration::from_millis(33)).map(Message::WelcomeFrame)
        } else {
            Subscription::none()
        },
        if fullscreen {
            iced::event::listen_with(|event, _, id| match event {
                iced::Event::Mouse(
                    iced::mouse::Event::CursorMoved { .. }
                    | iced::mouse::Event::ButtonPressed(_)
                    | iced::mouse::Event::ButtonReleased(_)
                    | iced::mouse::Event::WheelScrolled { .. },
                )
                | iced::Event::Keyboard(iced::keyboard::Event::KeyPressed { .. }) => {
                    Some(Message::CallGridActivity(id))
                }
                _ => None,
            })
        } else {
            Subscription::none()
        },
        if fullscreen && state.call_panel.toolbar_needs_tick() {
            time::every(Duration::from_millis(150)).map(Message::CallGridIdle)
        } else {
            Subscription::none()
        },
        state
            .chat_web
            .subscription(state.window)
            .map(Message::ChatWeb),
        Subscription::run_with(state.overlay_events.clone(), |events| {
            stream::unfold(events.clone(), |events| async {
                events.0.next().await;
                Some((Message::Overlay(game_overlay::Action::ShortcutWake), events))
            })
        }),
        game_overlay::focused_events(state),
        game_overlay::window_events(state.overlay.id),
        Subscription::run_with(state.event_signal.clone(), |events| {
            stream::unfold(events.clone(), |events| async {
                events.0.next().await;
                Some((Message::EventsReady, events))
            })
        }),
        talk_input::subscription(state.settings.talk_binding().filter(|_| {
            state.voice.channel.is_some() && !state.voice.muted && !state.voice.deafened
        })),
        settings::zoom_shortcuts().map(Message::Settings),
        state.activation.subscription().map(Message::Activation),
        state.tray.subscription().map(Message::Tray),
        iced::event::listen_with(|event, _, id| match event {
            iced::Event::Window(window::Event::Rescaled(scale)) => {
                Some(Message::ChatWeb(chat_web::Action::OwnerScale(id, scale)))
            }
            iced::Event::Window(window::Event::Focused) => Some(Message::WindowFocused(id, true)),
            iced::Event::Window(window::Event::Unfocused) => {
                Some(Message::WindowFocused(id, false))
            }
            iced::Event::Keyboard(iced::keyboard::Event::KeyPressed {
                key: iced::keyboard::Key::Named(iced::keyboard::key::Named::Escape),
                ..
            }) => Some(Message::CallEscape(id)),
            event => local_shortcuts::listen(event, id),
        }),
        window::resize_events().map(|(id, size)| Message::WindowResized(id, size)),
        time::every(Duration::from_millis(350)).map(|_| Message::GeometryTick),
        window::close_requests().map(Message::CloseRequested),
        room_files::file_drop(),
        state.drafts.save_tick().map(|()| Message::Tick),
        if pending_work {
            time::every(PENDING_WORK_INTERVAL).map(|_| Message::Tick)
        } else {
            Subscription::none()
        },
        if state.call_panel.snapshot.incoming.is_some()
            || state.call_panel.selection.is_some()
            || state.call_panel.tile_menu.is_some()
            || state.call_panel.missed_open
            || state.participant_voice.is_open()
            || state.screen_share.dialog_open()
        {
            Subscription::none()
        } else if state.settings.is_open() {
            dismiss_shortcut().map(|_| Message::Settings(settings::Message::Close))
        } else if state.contacts.is_open() {
            dismiss_shortcut().map(|_| Message::Contacts(contacts::Message::Close))
        } else if state.room_entry.is_open() {
            dismiss_shortcut().map(|_| Message::RoomEntry(room_entry::Message::Cancel))
        } else if state.chat_actions.dialog_open() {
            dismiss_shortcut().map(|_| Message::ChatActions(chat_actions::Message::Cancel))
        } else if state.files.dialog_open() {
            dismiss_shortcut().map(|_| Message::Files(room_files::Message::Close))
        } else if state.menu.is_some() {
            dismiss_shortcut().map(|_| Message::DismissMenu)
        } else if state.chat_mentions.is_open() {
            chat_mentions::shortcuts().map(Message::ChatMentions)
        } else if state.room_management.open {
            dismiss_shortcut().map(|_| Message::RoomManagement(room_management::Action::Close))
        } else if state.quality_open {
            dismiss_shortcut().map(|_| Message::CloseQuality)
        } else if state.profile_card.is_some() {
            dismiss_shortcut().map(|_| Message::CloseProfileCard)
        } else if state.history_search.is_open() && !state.chat_media.is_open() && !fullscreen {
            dismiss_shortcut().map(Message::DismissHistory)
        } else {
            Subscription::none()
        },
    ])
}

fn dismiss_shortcut() -> Subscription<window::Id> {
    use iced::keyboard::{Event, Key, key::Named};

    iced::event::listen_with(|event, _, id| match event {
        iced::Event::Keyboard(Event::KeyPressed {
            key: Key::Named(Named::Escape),
            repeat: false,
            ..
        }) => Some(id),
        _ => None,
    })
}

fn update<
    Workspace: RoomWorkspace
        + ProfileWorkspace
        + VoiceWorkspace
        + ScreenShareWorkspace
        + ContactWorkspace
        + AvatarWorkspace
        + BackupWorkspace
        + NetworkWorkspace
        + NotificationWorkspace
        + RetentionWorkspace,
    Exporter: ReportExporter,
>(
    state: &mut MainWindow<Workspace, Exporter>,
    message: Message,
) -> Task<Message> {
    let talk_binding = state
        .settings
        .talk_binding()
        .filter(|_| state.voice.channel.is_some() && !state.voice.muted && !state.voice.deafened);
    if state.focused_talk.bind(talk_binding) {
        state.workspace.focused_talk(None);
    }
    if message.dismisses_menu() {
        state.menu = None;
    }
    match message {
        Message::ChatWeb(action)
        | Message::Contacts(contacts::Message::Web(action))
        | Message::HistorySearch(history_search::Message::Web(action)) => {
            return state
                .chat_web
                .update(action, state.window, state.settings.profile_language())
                .map(Message::ChatWeb);
        }
        Message::CallEscape(id) if state.window == Some(id) && state.chat_web.is_open() => {
            state.chat_web.close()
        }
        Message::MainOpened(id) if state.window == Some(id) => {
            let palette = appearance::desktop_palette(state.settings.theme());
            let attach = state.tray.attach(id, palette).map(Message::TrayCanHide);
            let overlay = update_overlay(state, Some(game_overlay::Action::MainOpened));
            #[cfg(windows)]
            let video = crate::live_video::window_handle(id)
                .map(move |hwnd| Message::VideoWindow(id, hwnd));
            #[cfg(not(windows))]
            let video = Task::none();
            let geometry = window_geometry::restore(
                id,
                state.geometry,
                #[cfg(windows)]
                state.native_placement.clone(),
            );
            return Task::batch([attach, overlay, video, geometry]);
        }
        Message::GeometryReady => {
            state.geometry_ready = true;
            if let Some(id) = state.window {
                return window::size(id).map(move |size| Message::WindowResized(id, size));
            }
        }
        Message::GeometryTick if state.close_request.is_none() => {
            if let Some(id) = state.window {
                return state.capture_geometry(id);
            }
        }
        Message::GeometryObserved(geometry) => {
            state.geometry_pending = false;
            if let Some(geometry) = geometry
                && state.geometry != Some(geometry)
                && !state.call_panel.grid.is_fullscreen()
            {
                state.geometry = Some(geometry);
                state.workspace.remember_window_geometry(geometry);
            }
        }
        Message::TrayCanHide(can_hide) => state.tray_visibility.set_can_hide(can_hide),
        Message::Tray(TrayEvent::Availability(available)) => {
            if state.tray_visibility.set_available(available) && state.close_request.is_none() {
                return state.restore_main();
            }
        }
        Message::Tray(TrayEvent::Show) | Message::Activation(WindowActivationEvent::Requested)
            if state.close_request.is_none() =>
        {
            return state.restore_main();
        }
        Message::Tray(TrayEvent::Exit) => {
            state.settings.cancel_microphone_check();
            state.close_request = state.window;
        }
        Message::Tray(TrayEvent::ToggleStartup)
            if !state.startup_changing && state.close_request.is_none() =>
        {
            state.startup_changing = true;
            return state.tray.toggle_startup().map(Message::StartupChanged);
        }
        Message::StartupChanged(result) => {
            state.startup_changing = false;
            if result.is_err() {
                state.status = Some(Status::Text(state.copy.startup_change_failed.into()));
            }
        }
        Message::Overlay(game_overlay::Action::ShortcutEvents(generation, actions, status)) => {
            if state.overlay.accept_shortcut_events(generation, status) {
                return Task::batch(
                    actions
                        .into_iter()
                        .map(|action| apply_shortcut(state, action)),
                );
            }
        }
        Message::Overlay(action) | Message::Settings(settings::Message::Overlay(action)) => {
            return update_overlay(state, Some(action));
        }
        Message::ShortcutKey(id, event)
            if (state.window == Some(id) || state.stream_window.matches_window(id)) =>
        {
            if let Some(action) = state.overlay.focused_shortcut(&event) {
                return apply_shortcut(state, action);
            }
        }
        Message::Settings(settings::Message::Close) if state.overlay.previewing() => {
            return update_overlay(state, Some(game_overlay::Action::Done));
        }
        Message::CallEscape(id) if state.overlay.id == Some(id) => {
            return update_overlay(state, Some(game_overlay::Action::Done));
        }
        Message::CloseRequested(id) if state.overlay.id == Some(id) => {
            return update_overlay(state, Some(game_overlay::Action::Closed(id)));
        }
        Message::TalkInput(binding, input) => {
            if Some(binding) == talk_binding {
                state
                    .workspace
                    .focused_talk(state.focused_talk.update(binding, input));
            }
        }
        Message::RoomEntry(message)
            if state.panels_are_closed()
                && !state.chat_actions.dialog_open()
                && !state.files.dialog_open() =>
        {
            let available = state.can_change_room();
            let opening = state.transition == Some(RoomTransition::Opening);
            match state.room_entry.update(message, available, opening) {
                Some(room_entry::Effect::Focus) => return room_entry::focus(),
                Some(room_entry::Effect::OpenRoom(request)) => state.open(request),
                Some(room_entry::Effect::CancelOpening) => state.leave(),
                None => {}
            }
        }
        Message::Settings(settings::Message::Open(_)) if !state.room_input_available() => {}
        Message::Settings(message) => {
            if message.confirms_restore() && state.drafts.flush(&mut state.workspace, true).is_err()
            {
                state.settings.report_restore_failed();
                return Task::none();
            }
            let previous = state.settings.interface_preferences().appearance;
            let was_open = state.settings.is_open();
            let task = state
                .settings
                .update(&mut state.workspace, message, state.messages.len());
            return Task::batch([
                task.map(Message::Settings),
                state.sync_desktop_palette(previous),
                if was_open && !state.settings.is_open() {
                    state.timeline.position_after_layout()
                } else {
                    Task::none()
                },
                state.close_when_idle(),
            ]);
        }
        Message::Contacts(contacts::Message::Call(contact))
            if state.contacts.is_open() && state.can_change_room() =>
        {
            state.request_call(CallRequest::CallContacts([contact].into_iter().collect()));
        }
        Message::Contacts(contacts::Message::MissedCalls) if state.contacts.is_open() => {
            match state.workspace.call(CallRequest::ReadMissed) {
                Ok(()) => state.call_panel.missed_open = true,
                Err(error) => state.report_call_error(call_workspace::Error::Queue(error)),
            }
        }
        Message::CloseMissedCalls => state.call_panel.missed_open = false,
        Message::Call(request) => {
            let end = matches!(request, CallRequest::End);
            if end {
                state.screen_share.stop_watching(
                    state.room.as_ref().map(|room| room.session_id),
                    &mut state.workspace,
                );
            }
            if state.request_call(request) && end {
                state.call_panel.voice_page = false;
                state.call_panel.tile_menu = None;
                return state.call_fullscreen(crate::calls::Message::CallEnded);
            }
        }
        Message::ChooseCall if state.room_input_available() && state.transition.is_none() => {
            call_panel::selection::open(state);
        }
        Message::CallSelection(action) => call_panel::selection::update(state, action),
        Message::CallStreamsOnly(only) => state.request_call_layout(
            campfire_application::room::layout::Request::SetStreamsOnly(only),
        ),
        Message::CallStage(action) => call_panel::stage::update(state, action),
        Message::ScreenShare(message) => state.screen_share.update(
            message,
            state
                .room
                .as_ref()
                .filter(|_| state.transition.is_none())
                .map(|room| room.session_id),
            &mut state.workspace,
        ),
        Message::ParticipantVoice(message) => state.participant_voice.update(
            message,
            state
                .room
                .as_ref()
                .filter(|_| state.transition.is_none())
                .map(|room| room.session_id),
            &mut state.workspace,
        ),
        Message::CallVoice(request)
            if state.room.is_some() && state.transition.is_none() && !state.voice_pending =>
        {
            state.request_voice(request);
        }
        Message::OpenStreamWindow(peer) => {
            state.call_panel.tile_menu = None;
            return stream_window::open(state, peer);
        }
        #[cfg(windows)]
        Message::VideoWindow(id, hwnd) => {
            if state.window == Some(id) {
                state.live_video.attach(hwnd);
            } else {
                state.stream_window.attach(id, hwnd);
                if state.stream_window.matches_window(id) {
                    return state
                        .tray
                        .apply_palette(id, appearance::desktop_palette(state.settings.theme()));
                }
            }
        }
        Message::ReturnToChat => {
            return state.call_fullscreen(crate::calls::Message::ExitFullscreen);
        }
        Message::CallFullscreen => {
            return state.call_fullscreen(crate::calls::Message::ToggleFullscreen);
        }
        Message::CallGridActivity(id)
            if state.window == Some(id) && state.call_panel.grid.is_fullscreen() =>
        {
            state.call_panel.reveal_toolbar();
        }
        Message::CallGridPointer(hovered) if state.call_panel.grid.is_fullscreen() => {
            state.call_panel.hover_toolbar(hovered);
        }
        Message::CallStageResize(delta) if delta.is_finite() && state.call_chat_visible() => {
            let height = state.call_grid_height();
            state.call_panel.inline_height = Some(height + delta);
            state.call_panel.inline_height = Some(state.call_grid_height());
        }
        Message::CallGridIdle(now) => state.call_panel.expire_toolbar(now),
        Message::CallEscape(id) if state.stream_window.matches_window(id) => {
            return state.stream_window.close();
        }
        Message::CallEscape(id) if state.window == Some(id) => {
            if state.call_panel.snapshot.incoming.is_some() {
                return Task::none();
            }
            if state.call_panel.selection.take().is_some()
                || state.call_panel.tile_menu.take().is_some()
                || std::mem::take(&mut state.call_panel.missed_open)
            {
                return Task::none();
            }
            if state.screen_share.dialog_open() {
                state.screen_share.update(
                    screen_share::Message::Close,
                    state.room.as_ref().map(|room| room.session_id),
                    &mut state.workspace,
                );
                return Task::none();
            }
            if state.participant_voice.is_open() {
                state.participant_voice.close();
                return Task::none();
            }
            if state.room_input_available() && state.call_panel.grid.is_fullscreen() {
                return state.call_fullscreen(crate::calls::Message::ExitFullscreen);
            }
            if state.chat_mentions.is_open() && state.can_edit_composer() {
                let (focus, _) = state.chat_mentions.update(
                    chat_mentions::Message::Close,
                    state.drafts.text(),
                    &state.members,
                );
                return focus.map(Message::ChatMentions);
            }
            if state.chat_media.close() {
                return Task::none();
            }
            if state.room_input_available() && !state.history_search.is_open() {
                state
                    .call_panel
                    .grid
                    .update(crate::calls::Message::ClearFocus);
            }
        }
        Message::Contacts(contacts::Message::OpenRoom(room_id))
            if state.contacts.is_open() && state.can_change_room() =>
        {
            if state.saved.iter().any(|room| room.id == room_id) {
                let _ = state
                    .contacts
                    .update(&mut state.workspace, contacts::Message::Close);
                state.open(RoomRequest::Saved(room_id));
            }
        }
        Message::Contacts(contacts::Message::Library(request)) if state.contacts.is_open() => {
            return update(state, Message::Library(request));
        }
        Message::Contacts(message) if state.contacts.is_open() || state.room_input_available() => {
            return state
                .contacts
                .update(&mut state.workspace, message)
                .map(Message::Contacts);
        }
        Message::OpenHistory { all_rooms } if state.room_input_available() => {
            return state.open_history(all_rooms);
        }
        Message::LocalShortcut(id, action, chord)
            if state.window == Some(id)
                && state.room_input_available()
                && state.menu.is_none()
                && !local_shortcuts::reserved_for_talk(chord, state.settings.talk_binding())
                && !state.overlay.uses_binding(chord) =>
        {
            use local_shortcuts::Action;
            let fullscreen = state.call_panel.grid.is_fullscreen();
            match action {
                Action::Settings if !fullscreen && !state.history_search.is_open() => {
                    return state.settings.open_profile().map(Message::Settings);
                }
                Action::Find { all_rooms } if !fullscreen => return state.open_history(all_rooms),
                Action::Panels { reverse }
                    if !fullscreen
                        && !state.history_search.is_open()
                        && !state.chat_mentions.is_open()
                        && !state.chat_media.is_open() =>
                {
                    return panel_focus::cycle(reverse);
                }
                Action::Call(ShortcutAction::Fullscreen) if state.call_stage_active() => {
                    return state.call_fullscreen(crate::calls::Message::ToggleFullscreen);
                }
                Action::Call(action @ (ShortcutAction::Mute | ShortcutAction::Deafen)) => {
                    return apply_shortcut(state, action);
                }
                _ => {}
            }
        }
        Message::DismissHistory(id) if state.window == Some(id) && state.room_input_available() => {
            state.history_search.close();
        }
        Message::HistorySearch(history_search::Message::Jump(jump))
            if state.history_search.is_open() && state.can_change_room() =>
        {
            state.history_search.close();
            state.go_to_message(jump);
        }
        Message::HistorySearch(message) if state.history_search.is_open() => {
            return state
                .history_search
                .update(message)
                .map(Message::HistorySearch);
        }
        Message::ChatActions(chat_actions::Message::Jump(target, channel))
            if state.transition.is_none() && !state.chat_actions.is_busy() =>
        {
            state.chat_actions.update(chat_actions::Message::Cancel);
            state.overlay.reveal_chat();
            state.select_channel(channel);
            timeline::jump(state, target, channel);
        }
        Message::ChatActions(message)
            if state.panels_are_closed()
                && !state.room_entry.is_open()
                && !state.files.dialog_open()
                && state.transition.is_none()
                && state.room.is_some() =>
        {
            if let Some(action) = state.chat_actions.update(message)
                && let Err(error) = state.workspace.chat_action(action)
            {
                state.chat_actions.complete(Err(error));
            }
        }
        Message::Reactions(message)
            if state.room_input_available()
                && state.transition.is_none()
                && state.room.is_some() =>
        {
            state.reactions.update(message, &mut state.workspace);
        }
        Message::DropHover(id, true) => state.hovering_files = Some(id),
        Message::DropHover(id, false) if state.hovering_files == Some(id) => {
            state.hovering_files = None
        }
        Message::DropFile(id, path) => {
            state.hovering_files = None;
            if state.accepts_dropped_files(id) {
                state.files.update(room_files::Message::Dropped(path));
            }
        }
        Message::Files(room_files::Message::Image(action)) => {
            return state
                .files
                .image(action, state.attachment_images.as_ref())
                .map(Message::Files);
        }
        Message::Files(message)
            if state.panels_are_closed()
                && !state.room_entry.is_open()
                && !state.chat_actions.dialog_open()
                && state.transition.is_none()
                && state.room.is_some() =>
        {
            if let Some(request) = state.files.update(message) {
                let ticket = request.ticket;
                if let Err(error) = state.workspace.files(request) {
                    state.files.reject(ticket, error);
                }
            }
        }
        Message::OpenSaved(room) if state.can_change_room() && state.room_input_available() => {
            if state.saved.iter().any(|entry| entry.id == room) {
                state.open(RoomRequest::Saved(room));
            }
        }
        Message::RoomSearch(query) => state.room_search = query,
        Message::Library(request) if state.can_change_room() && state.room_input_available() => {
            use campfire_application::room::library::Request;
            let leaving = matches!(&request, Request::RemoveRoom(id)
                if state.room.as_ref().is_some_and(|room| &room.id == id));
            let result = if leaving {
                state.drafts.flush(&mut state.workspace, true)
            } else {
                Ok(())
            };
            if result
                .and_then(|()| state.workspace.change_library(request))
                .is_ok()
            {
                state.library_pending = true;
                if leaving {
                    state.transition = Some(RoomTransition::Leaving);
                    state.menu = None;
                }
            } else {
                state.status = Some(state.copy.library.save_failed.into());
            }
        }
        Message::Leave
            if state.room_input_available()
                && state.transition != Some(RoomTransition::Leaving)
                && !state.sending
                && !state.voice_pending
                && !state.chat_actions.is_busy()
                && !state.reactions.is_busy()
                && !state.files.is_sending() =>
        {
            state.leave();
        }
        Message::Voice(request)
            if state.room_input_available()
                && state.room.is_some()
                && state.transition.is_none()
                && !state.voice_pending =>
        {
            state.request_voice(request);
        }
        Message::Channel(channel) if state.room_input_available() && !state.sending => {
            state.select_channel(channel);
            // An end-anchored Iced scrollable measures offsets from the bottom.
            return iced::widget::operation::snap_to(
                Id::new("chat"),
                iced::widget::operation::RelativeOffset::START,
            );
        }
        Message::TimelineLatest => {
            state.timeline.clear();
            return iced::widget::operation::snap_to(
                timeline::scroll_id(),
                iced::widget::operation::RelativeOffset::START,
            );
        }
        Message::TimelineScroll(viewport) => {
            timeline::on_scroll(state, viewport);
            state.mark_visible_chat();
        }
        Message::MarkChatRead(room, channel) if state.room_input_available() => {
            state.mark_read(room, channel);
        }
        Message::JumpToChat(jump) if state.can_change_room() => state.go_to_message(jump),
        Message::TimelinePosition(ticket, offset) => {
            return state.timeline.position_set(ticket, offset);
        }
        Message::Draft(draft)
            if state.room_input_available() && !state.sending && state.transition.is_none() =>
        {
            state.chat_mentions.close();
            state.drafts.edit(draft);
        }
        Message::ChatMentions(chat_mentions::Message::Navigate(id, _))
            if state.window != Some(id) => {}
        Message::ChatMentions(message) if state.can_edit_composer() => {
            if matches!(message, chat_mentions::Message::Toggle) {
                state.chat_media.close();
            }
            let (effect, edited) =
                state
                    .chat_mentions
                    .update(message, state.drafts.text(), &state.members);
            if let Some(draft) = edited {
                state.drafts.edit(draft);
            }
            return effect.map(Message::ChatMentions);
        }
        Message::ChatMedia(message) => {
            let editable = state.can_edit_composer();
            if editable
                && matches!(
                    message,
                    chat_media::Message::Toggle | chat_media::Message::Insert(_)
                )
            {
                state.chat_mentions.close();
            }
            let session = state.room.as_ref().map(|room| room.session_id);
            let (work, emoji) =
                state
                    .chat_media
                    .update(message, state.media_library.as_ref(), session, editable);
            if let Some(emoji) = emoji
                && state.drafts.text().len() + emoji.len()
                    <= campfire_application::chat::media::MAX_CHAT_MESSAGE_BYTES
            {
                let mut text = String::with_capacity(state.drafts.text().len() + emoji.len());
                text.push_str(state.drafts.text());
                text.push_str(emoji);
                state.drafts.edit(text);
            }
            return work.map(Message::ChatMedia);
        }
        Message::Send if state.can_send() => {
            state.chat_mentions.close();
            let message = state.drafts.text().to_owned();
            match state.workspace.send(
                state.drafts.channel(),
                message,
                state.chat_media.selected(),
                state.chat_actions.reply_target(),
            ) {
                Ok(()) => state.sending = true,
                Err(error) => state.status = Some(Status::error(error, state.copy.room_status)),
            }
        }
        Message::CopyInvitation if state.room_input_available() => {
            room_management::update(
                state,
                room_management::Action::Request(
                    campfire_application::room::management::Request::CopyInvitation,
                ),
            );
        }
        Message::WelcomeFrame(now) => {
            state.welcome_frame = now
                .saturating_duration_since(state.welcome_start)
                .as_secs_f32();
        }
        Message::RoomManagement(action) => {
            if matches!(
                action,
                room_management::Action::Request(
                    campfire_application::room::management::Request::SetOrganizer { .. }
                )
            ) {
                state.call_panel.tile_menu = None;
                state.profile_card = None;
            }
            room_management::update(state, action);
        }
        Message::OpenQuality if state.room.is_some() && state.room_input_available() => {
            state.menu = None;
            state.history_search.close();
            state.quality_open = true;
        }
        Message::CloseQuality => state.quality_open = false,
        Message::OpenProfileCard(peer) if state.room_input_available() => {
            if state.workspace.profile_fingerprints(peer.clone()).is_ok() {
                state.profile_card = Some(profile_card::Panel {
                    peer,
                    fingerprints: None,
                });
            }
        }
        Message::CloseProfileCard => state.profile_card = None,
        Message::CopyFingerprint(hash) if state.profile_card.is_some() => {
            return clipboard::write(hash);
        }
        Message::ToggleMenu(menu) if state.room_input_available() => {
            state.menu = (state.menu != Some(menu)).then_some(menu);
        }
        Message::DismissMenu => state.menu = None,
        Message::ResizeSidebar(side, delta)
            if !state.library_pending && state.room_input_available() =>
        {
            let mut layout = state.preferred_layout();
            match side {
                sidebar_resize::Side::Channels => {
                    layout.channels = (f32::from(layout.channels) + delta)
                        .round()
                        .clamp(190.0, 420.0) as u16;
                }
                sidebar_resize::Side::Members => {
                    layout.members = (f32::from(layout.members) - delta)
                        .round()
                        .clamp(160.0, 360.0) as u16;
                }
            }
            state.layout_preview = Some(layout);
        }
        Message::SaveSidebar if !state.library_pending => {
            if let Some(layout) = state.layout_preview {
                if state
                    .workspace
                    .change_library(campfire_application::room::library::Request::SetLayout(
                        layout,
                    ))
                    .is_ok()
                {
                    state.library_pending = true;
                } else {
                    state.layout_preview = None;
                    state.participants_visible = state.library.layout.show_members;
                    state.status = Some(state.copy.library.save_failed.into());
                }
            }
        }
        Message::ToggleParticipants if state.room_input_available() && !state.library_pending => {
            if state.quality_open {
                state.quality_open = false;
                if state.participants_visible {
                    return Task::none();
                }
            }
            if state.history_search.is_open() {
                state.history_search.close();
                state.participants_visible = true;
            } else {
                state.participants_visible = !state.participants_visible;
            }
            let mut layout = state.preferred_layout();
            layout.show_members = state.participants_visible;
            state.layout_preview = Some(layout);
            return update(state, Message::SaveSidebar);
        }
        Message::DismissStatus if state.screen_share.notice().is_some() => {
            state.screen_share.dismiss_notice();
        }
        Message::DismissStatus if state.room_input_available() => state.status = None,
        Message::Tick | Message::EventsReady => {
            let drain_events = matches!(message, Message::EventsReady);
            state.screen_share.poll(&mut state.workspace);
            if drain_events {
                state.event_signal.0.begin_drain();
            }
            let mut delivery = None;
            if let Some(avatar) = state.settings.poll_avatar(&mut state.workspace) {
                state.account_avatar = avatar.map(appearance::DisplayAvatar::from);
            }
            if state.settings.poll_backup(&mut state.workspace)
                || state.settings.restore_is_scheduled()
            {
                state.close_request = state.window;
            }
            state.settings.poll_voice(&mut state.workspace);
            if let Some(id) = state.settings.poll_storage() {
                state.files.forget_local_copy(&id);
            }
            let _ = state.drafts.flush(&mut state.workspace, false);
            state.history_search.poll();
            let mut more_contacts = false;
            if drain_events {
                for remaining in (0..MAX_EVENTS_PER_TICK).rev() {
                    let Some(event) = state.workspace.poll_contact_event() else {
                        break;
                    };
                    state.contacts.apply(event);
                    more_contacts = remaining == 0;
                }
            }
            let previous_appearance = state.settings.interface_preferences().appearance;
            let profile_focus = match state.settings.poll_profile(&mut state.workspace) {
                Some(Ok(language)) => {
                    state.copy = (state.copy_for_language)(language);
                    state.tray.refresh_labels();
                    state.status = state
                        .status
                        .take()
                        .and_then(|status| status.translate(state.copy.room_status));
                    state.room_entry.set_copy(state.copy.room_status);
                    state.screen_share.set_copy(state.copy.screen_share);
                    state.settings.set_copy(state.copy.settings);
                    Task::none()
                }
                Some(Err(_)) if state.close_request.take().is_some() => {
                    state.settings.open_profile().map(Message::Settings)
                }
                _ => Task::none(),
            };
            let was_fullscreen = state.call_panel.grid.is_fullscreen();
            let mut more_room = false;
            if drain_events {
                let deadline = Instant::now() + Duration::from_millis(4);
                for remaining in (0..MAX_EVENTS_PER_TICK).rev() {
                    if Instant::now() >= deadline {
                        more_room = true;
                        break;
                    }
                    let Some(event) = state.workspace.poll() else {
                        break;
                    };
                    if let Some(next) = state.apply_room_event(event) {
                        delivery = Some(next);
                    }
                    more_room = remaining == 0;
                }
            }
            if state.close_request.is_none() {
                state.chat_actions.refresh_shared_pins(&mut state.workspace);
                state.mark_visible_chat();
            }
            let overlay_task = update_overlay(state, None);
            state.settings.set_in_voice(state.voice.channel.is_some());
            let binding = state.settings.talk_binding().filter(|_| {
                state.voice.channel.is_some() && !state.voice.muted && !state.voice.deafened
            });
            if state.focused_talk.bind(binding) {
                state.workspace.focused_talk(None);
            }
            if delivery.is_none() && !state.settings.allows_notifications() {
                delivery = state.notification_policy.dismiss();
            }
            call_panel::stage::reconcile(state);
            let main_mode = if was_fullscreen
                && !state.call_panel.grid.is_fullscreen()
                && !state.tray_visibility.is_hidden()
            {
                state.apply_main_mode(false)
            } else {
                Task::none()
            };
            let stream_window = stream_window::sync(state);
            return Task::batch([
                state.deliver_notification(delivery),
                if state.settings.is_open() {
                    Task::none()
                } else {
                    state.timeline.position_after_layout()
                },
                state
                    .clipboard_invitation
                    .take()
                    .map_or_else(Task::none, clipboard::write),
                state.close_when_idle(),
                main_mode,
                stream_window,
                overlay_task,
                profile_focus,
                state.sync_desktop_palette(previous_appearance),
                if more_contacts || more_room {
                    Task::done(Message::EventsReady)
                } else {
                    Task::none()
                },
            ]);
        }
        Message::WindowFocused(id, focused)
            if state.window == Some(id) || state.stream_window.matches_window(id) =>
        {
            state.focused = focused;
            if focused {
                if state.window == Some(id) {
                    state.tray_visibility.restored();
                }
                let delivery = state.notification_policy.dismiss();
                return Task::batch([
                    state.deliver_notification(delivery),
                    state.close_when_idle(),
                ]);
            }
        }
        Message::WindowResized(id, size) if state.window == Some(id) => {
            let scale = state.settings.interface_preferences().scale.factor();
            state.window_width = size.width * scale;
            state.window_height = size.height * scale;
        }
        Message::CloseRequested(id) if state.stream_window.matches_window(id) => {
            return state.stream_window.close();
        }
        Message::CloseRequested(id) if state.window == Some(id) => {
            state.chat_web.close();
            state.settings.cancel_microphone_check();
            if state.close_request.is_none()
                && state
                    .tray_visibility
                    .hide_on_close(state.settings.interface_preferences().close_to_tray)
            {
                state.focused = false;
                let _ = state.drafts.flush(&mut state.workspace, true);
                return window::set_mode(id, window::Mode::Hidden);
            }
            state.close_request = Some(id);
            let geometry = state.capture_geometry(id);
            return geometry.chain(state.close_when_idle());
        }
        Message::Activation(WindowActivationEvent::Opened(id)) if state.window == Some(id) => {
            return state.activation.attach(id);
        }
        _ => {}
    }
    state.close_when_idle()
}

fn apply_shortcut<Workspace: RoomWorkspace + ProfileWorkspace, Exporter>(
    state: &mut MainWindow<Workspace, Exporter>,
    action: ShortcutAction,
) -> Task<Message> {
    match action {
        ShortcutAction::Mute | ShortcutAction::Deafen => {
            let request = if action == ShortcutAction::Mute {
                VoiceRequest::ToggleMuted
            } else {
                VoiceRequest::ToggleDeafened
            };
            if let Err(error) = state.workspace.voice(request) {
                state.status = Some(Status::error(error, state.copy.room_status));
            }
            Task::none()
        }
        ShortcutAction::Overlay => update_overlay(state, Some(game_overlay::Action::Toggle)),
        ShortcutAction::Chat => {
            let toggle = update_overlay(state, Some(game_overlay::Action::ToggleChat));
            Task::batch([toggle, state.restore_main()])
        }
        ShortcutAction::Fullscreen => {
            let restore = state.restore_main();
            let fullscreen = state.call_fullscreen(crate::calls::Message::ToggleFullscreen);
            restore.chain(fullscreen)
        }
    }
}

fn update_overlay<Workspace: ProfileWorkspace, Exporter>(
    state: &mut MainWindow<Workspace, Exporter>,
    action: Option<game_overlay::Action>,
) -> Task<Message> {
    let Some(main) = state.window else {
        return Task::none();
    };
    state.overlay.zoom = state.settings.interface_preferences().scale.factor();
    let effect = action.map_or_else(Task::none, |action| state.overlay.update(action, main));
    state
        .overlay
        .poll(&mut state.workspace, state.close_request.is_some());
    let channel = state.voice.channel;
    let in_call = channel.is_some() && state.room.is_some();
    let participants =
        if in_call && (state.overlay.preferences.enabled || state.overlay.id.is_some()) {
            state
                .members
                .iter()
                .filter(|member| member.voice_channel == channel)
                .count()
        } else {
            0
        };
    let sync = state
        .overlay
        .sync(main, state.settings.talk_binding(), in_call, participants);
    Task::batch([effect, sync])
}

fn window_view<Workspace: RoomWorkspace, Exporter>(
    state: &MainWindow<Workspace, Exporter>,
    id: window::Id,
) -> Element<'_, Message> {
    let content = window_content(state, id);
    if state.hovering_files == Some(id) {
        let hint = if state.accepts_dropped_files(id) {
            crate::localization::tr!(drop_files_to_select_them_for_sending)
        } else {
            crate::localization::tr!(open_the_room_chat_to_drop_files)
        };
        stack![
            content,
            appearance::modal_overlay(
                container(text(hint))
                    .padding(16)
                    .style(appearance::dialog)
                    .into()
            )
        ]
        .into()
    } else {
        content
    }
}

fn window_content<Workspace: RoomWorkspace, Exporter>(
    state: &MainWindow<Workspace, Exporter>,
    id: window::Id,
) -> Element<'_, Message> {
    if state.overlay.id == Some(id) {
        return game_overlay::view(state, id);
    }
    if let Some(player) = stream_window::view(state, id) {
        return player;
    }
    #[cfg(windows)]
    state
        .live_video
        .set_zoom(state.settings.interface_preferences().scale.factor());
    let scale = state.settings.interface_preferences().scale.factor();
    let web = state
        .chat_web
        .dialog(scale)
        .map(|dialog| dialog.map(Message::ChatWeb));
    let incoming = call_panel::incoming(state);
    let settings_visible = state.settings.is_open() && incoming.is_none() && web.is_none();
    #[cfg(windows)]
    state.live_video.set_native_visibility(!settings_visible);
    let dialog = if incoming.is_some() {
        None
    } else {
        web.or_else(|| main_dialog(state))
    };
    let modal_visible = incoming.is_some() || dialog.is_some() || state.hovering_files.is_some();
    let fullscreen = state.call_panel.grid.is_fullscreen();
    let placement = if !fullscreen && !state.contacts.is_open() {
        state.history_search_placement()
    } else {
        None
    };
    let drawer = match placement {
        Some(history_search::Placement::Drawer(width)) => {
            state.history_search.pane(state.copy.history_search, width)
        }
        _ => None,
    };
    let content = (!settings_visible).then(|| {
        if fullscreen {
            let panel = call_panel::fullscreen_view(state, modal_visible);
            if let Some(notice) = state.screen_share.notice() {
                column![chat::notice(notice, state.copy.dismiss_notice), panel]
                    .height(Length::Fill)
                    .into()
            } else {
                panel
            }
        } else {
            view(state, modal_visible || drawer.is_some(), placement)
        }
    });
    let mut layers = stack![container(workspace_layer::view(content)).style(appearance::workspace)]
        .width(Length::Fill)
        .height(Length::Fill);
    if !settings_visible && let Some(drawer) = drawer {
        layers = layers.push(container(iced::widget::opaque(drawer)).align_right(Length::Fill));
    }
    if let Some(outgoing) = call_panel::outgoing(state) {
        layers = layers.push(outgoing);
    }
    if let Some(incoming) = incoming {
        layers = layers.push(iced::widget::opaque(
            container(incoming).center(Length::Fill),
        ));
    } else if let Some(dialog) = dialog {
        layers = layers.push(appearance::modal_overlay(dialog));
    }
    layers.into()
}

fn view<Workspace: RoomWorkspace, Exporter>(
    state: &MainWindow<Workspace, Exporter>,
    modal_visible: bool,
    search_placement: Option<history_search::Placement>,
) -> Element<'_, Message> {
    let copy = state.copy;
    if state.contacts.is_open() {
        let page = state
            .contacts
            .view(
                copy.contacts,
                copy.place_call,
                copy.call.missed,
                &state.chat_web,
                contacts::LibraryView {
                    copy: copy.library,
                    preferences: &state.library,
                    pending: state.library_pending,
                    members: &state.members,
                    playing: copy.settings.game_activity.playing,
                },
            )
            .map(Message::Contacts);
        return if let Some(banner) = state.settings.update_banner() {
            column![banner.map(Message::Settings), page]
                .height(Length::Fill)
                .into()
        } else {
            page
        };
    }
    let content = match (&state.room, state.transition) {
        (_, Some(RoomTransition::Opening)) if !state.room_entry.is_open() => empty_workspace(
            state,
            column![
                text(copy.opening).size(19),
                button(copy.cancel)
                    .style(appearance::quiet)
                    .on_press(Message::Leave),
            ]
            .align_x(iced::Alignment::Center)
            .spacing(12)
            .into(),
        ),
        (Some(room), _) => chat::view(state, room, modal_visible),
        (None, _) => {
            let seconds = if state.animate_welcome() {
                state.welcome_frame
            } else {
                0.0
            };
            empty_workspace(
                state,
                column![
                    welcome_fire::view(seconds),
                    text(crate::localization::tr!(welcome_join_fire)).size(27),
                    text(copy.choose_room).size(14),
                    button(copy.room_entry.add_room).on_press_maybe(
                        state
                            .room_input_available()
                            .then_some(Message::RoomEntry(room_entry::Message::Open))
                    ),
                ]
                .spacing(11)
                .align_x(iced::Alignment::Center)
                .into(),
            )
        }
    };
    let content = if state.room.is_some() && state.transition != Some(RoomTransition::Opening) {
        content
    } else {
        panel_focus::Panel::Content.wrap(content)
    };
    let mut workspace = row![
        panel_focus::Panel::Rooms.wrap(navigation::room_rail(state)),
        navigation::separator(),
        panel_focus::Panel::Channels.wrap(navigation::sidebar(state)),
        sidebar_resize::divider(sidebar_resize::Side::Channels),
        content,
    ]
    .width(Length::Fill)
    .height(Length::Fill);
    // Appending a pane leaves the timeline and its scroll state in the same widget slot.
    if let Some(history_search::Placement::Beside(width)) = search_placement
        && let Some(search) = state.history_search.pane(copy.history_search, width)
    {
        workspace = workspace.push(search);
    }
    workspace.into()
}

fn main_dialog<Workspace: RoomWorkspace, Exporter>(
    state: &MainWindow<Workspace, Exporter>,
) -> Option<Element<'_, Message>> {
    let copy = state.copy;
    if let Some(panel) = call_panel::dialog(state) {
        Some(panel)
    } else if let Some(panel) = call_panel::missed_calls(state) {
        Some(panel)
    } else if let Some(panel) = state.settings.view(
        state.account_avatar.as_ref(),
        &state.overlay,
        copy.overlay,
        state.tray_visibility.available(),
    ) {
        Some(panel.map(Message::Settings))
    } else if state.room_entry.is_open() {
        let opening = (state.transition == Some(RoomTransition::Opening))
            .then_some(state.status.as_ref().map_or(copy.opening, Status::text));
        Some(
            state
                .room_entry
                .view(copy.room_entry, opening)
                .map(Message::RoomEntry),
        )
    } else if let Some(dialog) = state.screen_share.dialog(&state.members) {
        Some(dialog.map(Message::ScreenShare))
    } else if let Some(dialog) = room_management::view(state) {
        Some(dialog)
    } else if let Some(dialog) = profile_card::view(state) {
        Some(dialog)
    } else if let Some(dialog) = state.chat_actions.view(copy.chat_actions) {
        Some(dialog.map(Message::ChatActions))
    } else {
        state
            .room
            .as_ref()
            .and_then(|room| {
                state.files.view(
                    copy.files,
                    &room.title,
                    copy.channels[channel_index(state.drafts.channel())],
                )
            })
            .map(|dialog| dialog.map(Message::Files))
    }
}

fn empty_workspace<'a, Workspace, Exporter>(
    state: &'a MainWindow<Workspace, Exporter>,
    content: Element<'a, Message>,
) -> Element<'a, Message> {
    let mut body = column![].width(Length::Fill).height(Length::Fill);
    if let Some(banner) = state.settings.update_banner() {
        body = body.push(banner.map(Message::Settings));
    }
    if let Some(status) = &state.status {
        body = body.push(chat::notice(status.text(), state.copy.dismiss_notice));
    }
    container(body.push(container(content).center(Length::Fill).padding(24)))
        .style(appearance::workspace)
        .into()
}
