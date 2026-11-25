//! Iced desktop presentation. The composition root supplies its application ports.

mod build_information;
pub mod calls;
mod license_notices;
mod profile;
mod window_activation;

pub use build_information::BuildInformationCopy;
pub use license_notices::LicenseNoticesCopy;
pub use profile::{ProfileCopy, run_profile_editor};
pub use window_activation::{WindowActivation, WindowActivationEvent};

mod main_window;
pub use main_window::{
    AvatarCopy, BackupCopy, ChatActionsCopy, ContactsCopy, HistorySearchCopy, InterfaceCopy,
    MainWindowCopy, MainWindowSetup, NetworkCopy, NotificationCopy, ReactionCopy, RetentionCopy,
    RoomEntryCopy, RoomFilesCopy, SavedRoom, SettingsCopy, SettingsSetup, StatusCopy, StorageCopy,
    VoiceSettingsCopy, run_main_window,
};

mod room_voice;
pub use room_voice::VoiceCopy;
