#[cfg(target_os = "linux")]
mod linux;
mod tray;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "linux")]
use linux as os;
#[cfg(windows)]
use windows as os;

pub use os::{InstanceGuard, NativeActivation};
use os::{set_startup, startup_enabled};
pub use tray::DesktopTray;
