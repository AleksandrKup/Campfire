use campfire_application::desktop::{OverlayPlatform, ShortcutStatus};
use campfire_application::{
    profile::preferences::{GlobalShortcuts, ShortcutAction, TalkShortcut},
    session::{EventSignal, NextEvent},
};
use raw_window_handle::RawWindowHandle;
use std::sync::Arc;
use tokio::sync::Notify;

#[cfg(windows)]
#[path = "game_overlay/windows.rs"]
mod windows;

#[cfg(target_os = "linux")]
#[path = "game_overlay/linux.rs"]
mod linux;

#[derive(Default)]
pub struct DesktopOverlay {
    wake: Arc<OverlayWake>,
}

#[derive(Default)]
struct OverlayWake(Notify);

impl EventSignal for OverlayWake {
    fn next(&self) -> NextEvent<'_> {
        Box::pin(self.0.notified())
    }

    fn begin_drain(&self) {}
}

impl OverlayPlatform for DesktopOverlay {
    fn event_signal(&self) -> Arc<dyn EventSignal> {
        self.wake.clone()
    }

    fn configure_shortcut(
        &self,
        window: RawWindowHandle,
        preferences: &GlobalShortcuts,
        talk: Option<TalkShortcut>,
        labels: [&'static str; campfire_application::desktop::shortcuts::ACTION_COUNT],
    ) -> ShortcutStatus {
        let wake = self.wake.clone();
        crate::global_shortcuts::configure_shortcuts(
            window,
            preferences,
            talk,
            labels,
            Arc::new(move || wake.0.notify_one()),
        )
    }

    fn shortcut_events(&self) -> (Vec<ShortcutAction>, ShortcutStatus) {
        crate::global_shortcuts::shortcut_events()
    }

    fn prepare(&self, window: RawWindowHandle, header_height: f32) -> Result<Option<f32>, String> {
        #[cfg(windows)]
        {
            windows::prepare(window, header_height)
                .map(Some)
                .map_err(|error| error.to_string())
        }
        #[cfg(target_os = "linux")]
        {
            let _ = header_height;
            linux::prepare(window).map_err(|error| error.to_string())
        }
        #[cfg(not(any(windows, target_os = "linux")))]
        {
            let _ = (window, header_height);
            Ok(None)
        }
    }
    #[cfg(windows)]
    fn set_visibility(&self, window: RawWindowHandle, visible: bool) {
        windows::set_visibility(window, visible);
    }
}
