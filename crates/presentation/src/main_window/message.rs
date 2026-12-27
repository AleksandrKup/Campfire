use super::{
    call_panel, chat_actions, chat_media, chat_mentions, chat_web, contacts, game_overlay,
    history_search, local_shortcuts, navigation, participant_voice, reactions, room_entry,
    room_files, room_management, screen_share, settings, sidebar_resize, talk_input, timeline,
};
use crate::WindowActivationEvent;
use campfire_application::{
    calls::Request as CallRequest, desktop::TrayEvent, profile::preferences::ShortcutBinding,
    room::TextChannel, room::VoiceRequest,
};
use iced::window;

#[derive(Clone, Debug)]
pub(super) enum Message {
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
    DraftAction(iced::widget::text_editor::Action),
    Send,
    CopyInvitation,
    RoomManagement(room_management::Action),
    OpenQuality,
    CloseQuality,
    OpenProfileCard(Option<String>),
    CloseProfileCard,
    ToggleProfileFingerprints,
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
    CallToolbarVisible(bool),
    CallStageResize(f32),
    ReturnToChat,
    CallEscape(window::Id),
    EventsReady,
    VideoReady,
    Tick,
    GeometryReady,
    GeometryTick,
    GeometryObserved(Option<campfire_application::desktop::window_geometry::Geometry>),
    WindowMoved(window::Id),
    WindowResized(window::Id, iced::Size),
    WindowFocused(window::Id, bool),
    CloseRequested(window::Id),
    CancelExit,
    ExitWithoutSaving,
    Activation(WindowActivationEvent),
    MainOpened(window::Id),
    Tray(TrayEvent),
    TrayCanHide(bool),
    StartupChanged(Result<(), ()>),
}

impl Message {
    pub(super) fn dismisses_menu(&self) -> bool {
        !matches!(
            self,
            Self::CallEscape(_)
                | Self::TalkInput(..)
                | Self::ChatWeb(..)
                | Self::Contacts(contacts::Message::Web(..))
                | Self::Overlay(..)
                | Self::ShortcutKey(..)
                | Self::LocalShortcut(..)
                | Self::ToggleMenu(_)
                | Self::EventsReady
                | Self::VideoReady
                | Self::Tick
                | Self::GeometryReady
                | Self::GeometryTick
                | Self::GeometryObserved(_)
                | Self::RoomSearch(_)
                | Self::ResizeSidebar(..)
                | Self::SaveSidebar
                | Self::Library(_)
                | Self::Contacts(contacts::Message::Search(_) | contacts::Message::Library(_))
                | Self::CallToolbarVisible(..)
                | Self::CallStageResize(..)
                | Self::WindowMoved(_)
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
