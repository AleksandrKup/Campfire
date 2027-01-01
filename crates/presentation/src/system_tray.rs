//! Tray events are independent of the main window's visibility and redraws.
use campfire_application::desktop::{DesktopPalette, TrayEvent, TrayPlatform};
use iced::{Subscription, Task, futures::stream, window};
use std::{
    hash::{Hash, Hasher},
    sync::Arc,
};

#[derive(Clone)]
pub(crate) struct SystemTray(pub Arc<dyn TrayPlatform>);

impl Hash for SystemTray {
    fn hash<H: Hasher>(&self, state: &mut H) {
        Arc::as_ptr(&self.0).hash(state);
    }
}

impl SystemTray {
    pub fn startup_enabled(&self) -> bool {
        self.0.startup_enabled()
    }
    pub fn refresh_labels(&self) {
        self.0.set_labels(crate::localization::tray_labels());
    }

    pub fn subscription(&self) -> Subscription<TrayEvent> {
        Subscription::run_with(self.clone(), |tray| {
            stream::unfold(tray.clone(), |tray| async {
                let event = tray.0.next_event().await?;
                Some((event, tray))
            })
        })
    }

    pub fn apply_palette<Message: Send + 'static>(
        &self,
        id: window::Id,
        palette: DesktopPalette,
    ) -> Task<Message> {
        let tray = self.0.clone();
        window::run(id, move |window| {
            if let Ok(handle) = window.window_handle() {
                tray.apply_palette(handle.as_raw(), palette);
            }
        })
        .discard()
    }

    pub fn attach(&self, id: window::Id, palette: DesktopPalette) -> Task<bool> {
        let tray = self.0.clone();
        window::run(id, move |window| {
            window.window_handle().is_ok_and(|handle| {
                tray.apply_palette(handle.as_raw(), palette);
                tray.attach(handle.as_raw())
            })
        })
    }

    pub fn toggle_startup(&self) -> Task<Result<(), ()>> {
        let tray = self.0.clone();
        Task::perform(async move { tray.toggle_startup().await }, |result| result)
    }
}

pub(crate) struct Visibility {
    available: bool,
    can_hide: bool,
    hidden: bool,
    focused: bool,
}

impl Default for Visibility {
    fn default() -> Self {
        Self {
            available: false,
            can_hide: false,
            hidden: false,
            focused: true,
        }
    }
}

impl Visibility {
    pub fn available(&self) -> bool {
        self.available && self.can_hide
    }

    pub fn set_can_hide(&mut self, can_hide: bool) {
        self.can_hide = can_hide;
    }

    pub fn hide_on_close(&mut self, enabled: bool) -> bool {
        if enabled && self.available() {
            self.hidden = true;
            self.focused = false;
            return true;
        }
        false
    }

    pub fn is_hidden(&self) -> bool {
        self.hidden
    }

    pub fn set_focused(&mut self, focused: bool) {
        // Windows can focus the hidden owner of the tray menu. Remember native
        // focus, but only an explicit show request can make the window visible.
        self.focused = focused;
    }

    pub fn is_focused(&self) -> bool {
        self.focused && !self.hidden
    }

    pub fn mode(&self, fullscreen: bool) -> window::Mode {
        if self.hidden {
            window::Mode::Hidden
        } else if fullscreen {
            window::Mode::Fullscreen
        } else {
            window::Mode::Windowed
        }
    }

    #[must_use]
    pub fn show(&mut self, fullscreen: bool) -> window::Mode {
        self.hidden = false;
        self.mode(fullscreen)
    }

    /// Restore a hidden window if the shell can no longer provide a way back.
    pub fn set_available(&mut self, available: bool) -> bool {
        self.available = available;
        !available && self.hidden
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tray_menu_focus_does_not_consume_the_next_show_request() {
        let mut tray = Visibility::default();
        tray.set_can_hide(true);
        tray.set_available(true);
        assert!(tray.is_focused());

        for dismiss_menu in [false, true] {
            assert!(tray.hide_on_close(true));
            assert!(!tray.is_focused());
            tray.set_focused(true);
            assert!(tray.is_hidden(), "menu focus must not show the main window");
            assert!(!tray.is_focused());
            if dismiss_menu {
                tray.set_focused(false);
            }
            assert_eq!(tray.show(false), window::Mode::Windowed);
            assert!(!tray.is_hidden());
            assert_eq!(tray.is_focused(), !dismiss_menu);
            tray.set_focused(true);
            assert!(tray.is_focused());
        }
    }

    #[test]
    fn tray_show_reasserts_the_selected_mode_even_after_a_missed_show() {
        let mut tray = Visibility::default();
        tray.set_can_hide(true);
        tray.set_available(true);
        for (fullscreen, expected) in [
            (true, window::Mode::Fullscreen),
            (false, window::Mode::Windowed),
        ] {
            assert!(tray.hide_on_close(true));
            tray.set_focused(false);
            assert_eq!(tray.mode(fullscreen), window::Mode::Hidden);
            assert_eq!(tray.show(fullscreen), expected);
            assert_eq!(tray.show(fullscreen), expected);
            assert!(!tray.is_focused());
            tray.set_focused(true);
            assert!(tray.is_focused());
            tray.set_focused(false);
            assert!(!tray.is_focused() && !tray.is_hidden());
        }
    }

    #[test]
    fn hiding_requires_an_available_tray_and_losing_the_icon_restores_the_window() {
        let mut tray = Visibility::default();
        assert!(!tray.hide_on_close(true));
        assert!(!tray.set_available(true));
        assert!(!tray.hide_on_close(true));
        tray.set_can_hide(true);
        assert!(!tray.hide_on_close(false));
        assert!(tray.hide_on_close(true));
        assert_eq!(tray.show(false), window::Mode::Windowed);
        assert!(!tray.is_hidden());
        assert!(tray.hide_on_close(true));
        assert!(tray.set_available(false));
        assert_eq!(tray.show(true), window::Mode::Fullscreen);
        assert!(!tray.hide_on_close(true));
    }
}
