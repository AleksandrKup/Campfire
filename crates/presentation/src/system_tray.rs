//! Tray events are independent of the main window's visibility and redraws.
use iced::window::raw_window_handle::RawWindowHandle;
use iced::{Subscription, Task, futures::stream, window};
use std::{
    future::Future,
    hash::{Hash, Hasher},
    pin::Pin,
    sync::Arc,
};

#[derive(Clone, Copy, Debug)]
pub enum TrayEvent {
    Availability(bool),
    Show,
    Exit,
    ToggleStartup,
}

pub type TrayEvents<'a> = Pin<Box<dyn Future<Output = Option<TrayEvent>> + Send + 'a>>;
pub type StartupChange<'a> = Pin<Box<dyn Future<Output = Result<(), ()>> + Send + 'a>>;

pub trait TrayPlatform: Send + Sync {
    /// Connect to the main window and report whether its backend supports hiding.
    fn attach(&self, window: RawWindowHandle) -> bool;
    fn next_event(&self) -> TrayEvents<'_>;
    fn toggle_startup(&self) -> StartupChange<'_>;
}

#[derive(Clone)]
pub(crate) struct SystemTray(pub Arc<dyn TrayPlatform>);

impl Hash for SystemTray {
    fn hash<H: Hasher>(&self, state: &mut H) {
        Arc::as_ptr(&self.0).hash(state);
    }
}

impl SystemTray {
    pub fn subscription(&self) -> Subscription<TrayEvent> {
        Subscription::run_with(self.clone(), |tray| {
            stream::unfold(tray.clone(), |tray| async {
                let event = tray.0.next_event().await?;
                Some((event, tray))
            })
        })
    }

    pub fn attach(&self, id: window::Id) -> Task<bool> {
        let tray = self.0.clone();
        window::run(id, move |window| {
            window
                .window_handle()
                .is_ok_and(|handle| tray.attach(handle.as_raw()))
        })
    }

    pub fn toggle_startup(&self) -> Task<Result<(), ()>> {
        let tray = self.0.clone();
        Task::perform(async move { tray.toggle_startup().await }, |result| result)
    }
}

#[derive(Default)]
pub(crate) struct Visibility {
    available: bool,
    can_hide: bool,
    hidden: bool,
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
            return true;
        }
        false
    }

    pub fn restored(&mut self) -> bool {
        std::mem::take(&mut self.hidden)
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
    fn only_an_opted_in_window_with_a_registered_icon_can_hide() {
        let mut tray = Visibility::default();
        assert!(!tray.hide_on_close(true));
        assert!(!tray.set_available(true));
        assert!(!tray.hide_on_close(true));
        tray.set_can_hide(true);
        assert!(!tray.hide_on_close(false));
        assert!(tray.hide_on_close(true));
        assert!(tray.restored());
        assert!(!tray.restored());
    }

    #[test]
    fn losing_the_icon_provides_a_way_back_to_a_hidden_window() {
        let mut tray = Visibility::default();
        tray.set_available(true);
        tray.set_can_hide(true);
        assert!(tray.hide_on_close(true));
        assert!(tray.set_available(false));
        assert!(tray.restored());
        assert!(!tray.hide_on_close(true));
    }
}
