//! Native desktop adapters for operating-system integration and the room session.

pub mod chat_web;
mod desktop_integration;
pub mod desktop_ui;
mod game_overlay;
mod global_shortcuts;
pub mod room_media;
#[cfg(windows)]
pub mod window_geometry;

#[cfg(target_os = "linux")]
pub use desktop_integration::package_launcher;
pub use desktop_integration::{DesktopTray, InstanceGuard, NativeActivation};
pub use game_overlay::DesktopOverlay;
