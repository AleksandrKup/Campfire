//! Iced desktop presentation. The composition root supplies its application ports.

pub mod calls;
mod profile;
mod window_activation;

pub use profile::{ProfileCopy, run_profile_editor};
pub use window_activation::{WindowActivation, WindowActivationEvent};

mod main_window;
pub use main_window::{MainWindowCopy, SavedRoom, run_main_window};

mod room_voice;
pub use room_voice::VoiceCopy;
