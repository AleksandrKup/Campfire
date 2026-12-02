//! Native window integration ports shared by the presentation and platform adapters.
use crate::{
    profile::preferences::{GlobalShortcuts, ShortcutAction, ShortcutBinding, TalkShortcut},
    session::EventSignal,
};
use raw_window_handle::RawWindowHandle;
use std::path::{Path, PathBuf};
use std::{future::Future, pin::Pin, sync::Arc};

pub mod shortcuts;
pub mod window_geometry;

#[derive(Clone, Copy, Debug)]
pub enum TrayEvent {
    Availability(bool),
    Show,
    Exit,
    ToggleStartup,
}

pub type TrayEvents<'a> = Pin<Box<dyn Future<Output = Option<TrayEvent>> + Send + 'a>>;
pub type StartupChange<'a> = Pin<Box<dyn Future<Output = Result<(), ()>> + Send + 'a>>;

#[derive(Clone, Copy)]
pub struct TrayLabels {
    pub open: &'static str,
    pub startup: &'static str,
    pub exit: &'static str,
    pub fixture_title: &'static str,
}

/// Colors resolved by the presentation layer for the native window and tray.
#[derive(Clone, Copy)]
pub struct DesktopPalette {
    pub caption: [u8; 3],
    pub menu: [u8; 3],
    pub hover: [u8; 3],
    pub divider: [u8; 3],
    pub text: [u8; 3],
    pub accent: [u8; 3],
    pub danger: [u8; 3],
}

pub trait TrayPlatform: Send + Sync {
    fn apply_palette(&self, window: RawWindowHandle, palette: DesktopPalette);
    /// Connect to the main window and report whether its backend supports hiding.
    fn attach(&self, window: RawWindowHandle) -> bool;
    fn set_labels(&self, labels: TrayLabels);
    fn next_event(&self) -> TrayEvents<'_>;
    fn toggle_startup(&self) -> StartupChange<'_>;
    fn startup_enabled(&self) -> bool {
        false
    }
}

/// Native overlay and shortcut registrations belong to the window thread.
pub trait OverlayPlatform: Send + Sync {
    fn event_signal(&self) -> Arc<dyn EventSignal>;
    fn configure_shortcut(
        &self,
        window: RawWindowHandle,
        preferences: &GlobalShortcuts,
        talk: Option<TalkShortcut>,
        labels: [&'static str; shortcuts::ACTION_COUNT],
    ) -> ShortcutStatus;
    fn shortcut_events(&self) -> (Vec<ShortcutAction>, ShortcutStatus);
    /// Prepare a hidden overlay before it becomes visible. Returns the work-area height if known.
    fn prepare(&self, window: RawWindowHandle, header_height: f32) -> Result<Option<f32>, String>;

    #[cfg(windows)]
    fn set_visibility(&self, window: RawWindowHandle, visible: bool);
}

#[derive(Clone, Debug, Default)]
pub struct ShortcutStatus {
    pub focused_fallback: [Option<ShortcutBinding>; ShortcutAction::ALL.len()],
    pub errors: Vec<shortcuts::ShortcutIssue>,
}

pub trait TalkInput {
    fn pressed(&mut self, shortcut: TalkShortcut) -> bool;
    fn release(&mut self);
    fn set_label(&mut self, label: &'static str);
}

pub trait DesktopUi: Send + Sync + 'static {
    fn steam_name(&self) -> Option<String> {
        None
    }
    fn talk_input(&self, label: &'static str) -> Box<dyn TalkInput>;
    fn pick_update(&self, label: &str, extension: &str) -> Option<PathBuf>;
    fn pick_attachments(&self, title: &str) -> Vec<PathBuf>;
    /// Read and encode a clipboard image on a blocking worker, without creating a source file.
    fn clipboard_image(&self) -> Result<Option<Arc<[u8]>>, ClipboardImageError>;
    fn pick_avatar(&self, title: &str, filter: &str) -> Option<PathBuf>;
    fn pick_game(&self, title: &str, executable_label: &str) -> Option<PathBuf>;
    fn pick_backup(&self, directory: &Path, title: &str, filter: &str) -> Option<PathBuf>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClipboardImageError {
    Unavailable,
    TooLarge,
    InvalidImage,
}
