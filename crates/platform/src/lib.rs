//! Native desktop adapters for operating-system integration and the room session.

mod desktop_integration;
pub mod desktop_ui;
mod game_overlay;
mod global_shortcuts;
pub mod room_media;

pub use desktop_integration::{DesktopTray, InstanceGuard, NativeActivation};
pub use game_overlay::DesktopOverlay;
