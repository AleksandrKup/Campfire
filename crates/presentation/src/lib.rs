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
    ChatActionsCopy, ContactsCopy, HistorySearchCopy, MainWindowCopy, MainWindowSetup,
    ReactionCopy, RoomEntryCopy, RoomFilesCopy, SavedRoom, SettingsCopy, run_main_window,
};

mod room_voice;
pub use room_voice::VoiceCopy;
