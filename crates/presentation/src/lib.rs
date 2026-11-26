//! Iced desktop presentation. The composition root supplies its application ports.

mod build_information;
pub mod calls;
mod license_notices;
pub mod live_video;
pub mod localization;
mod profile;
mod system_tray;
mod window_activation;

pub use build_information::BuildInformationCopy;
pub use license_notices::LicenseNoticesCopy;
pub use profile::{ProfileCopy, run_profile_editor};
pub use system_tray::{StartupChange, TrayEvent, TrayEvents, TrayPlatform};
pub use window_activation::{WindowActivation, WindowActivationEvent};

mod main_window;
pub use main_window::{
    AvatarCopy, BackupCopy, CallCopy, ChatActionsCopy, ContactsCopy, HistorySearchCopy,
    InterfaceCopy, MainWindowCopy, MainWindowSetup, NetworkCopy, NotificationCopy, OverlayCopy,
    OverlayPlatform, ParticipantVoiceCopy, ReactionCopy, RetentionCopy, RoomEntryCopy,
    RoomFilesCopy, RoomStatusCopy, SavedRoom, ScreenShareCopy, SettingsCopy, SettingsSetup,
    ShortcutStatus, StatusCopy, StorageCopy, VoiceSettingsCopy, run_main_window,
};

mod room_voice;
pub use room_voice::VoiceCopy;
