use super::{MainWindow, Message, appearance, window_geometry};
use crate::WindowActivation;
use campfire_application::{
    profile::preferences::Appearance, room::RoomWorkspace, session::QueueUnavailable,
};
use iced::{Task, window};

impl<Workspace: RoomWorkspace, Exporter> MainWindow<Workspace, Exporter> {
    pub(super) fn sync_desktop_palette(&self, previous: Appearance) -> Task<Message> {
        if self.settings.interface_preferences().appearance == previous {
            return Task::none();
        }
        let palette = appearance::desktop_palette(self.settings.theme());
        Task::batch(
            self.window
                .into_iter()
                .chain(self.stream_window.window())
                .map(|id| self.tray.apply_palette(id, palette)),
        )
    }

    pub(super) fn close_when_idle(&mut self) -> Task<Message>
    where
        Workspace: campfire_application::screen_share::Workspace,
    {
        if self.close_request.is_some() {
            self.screen_share.flush_volumes(&mut self.workspace, true);
        }
        if !self.screen_share.has_pending_volume_save()
            && !self.settings.is_writing()
            && !self.overlay.needs_poll()
            && !self.startup_changing
            && !self.library_pending
            && !self.geometry_pending
            && !self.sending
            && !self.chat_actions.is_busy()
            && !self.reactions.is_busy()
            && !self.files.is_sending()
            && !self.call_panel.layout_pending
            && self.close_request.is_some()
            && self.drafts.flush(&mut self.workspace, true) != Err(QueueUnavailable::Full)
        {
            self.close_request = None;
            self.chat_web.close();
            return iced::exit();
        }
        Task::none()
    }

    pub(super) fn capture_geometry(&mut self, id: window::Id) -> Task<Message> {
        if !self.geometry_ready
            || self.geometry_pending
            || self.tray_visibility.is_hidden()
            || self.call_panel.grid.is_fullscreen()
        {
            return Task::none();
        }
        self.geometry_pending = true;
        window_geometry::capture(
            id,
            #[cfg(windows)]
            self.native_placement.clone(),
            #[cfg(not(windows))]
            self.geometry,
        )
        .map(Message::GeometryObserved)
    }

    pub(super) fn restore_main(&mut self) -> Task<Message> {
        let Some(id) = self.window else {
            return Task::none();
        };
        let show = if self.tray_visibility.restored() {
            self.apply_main_mode(self.call_panel.grid.is_fullscreen())
        } else {
            Task::none()
        };
        show.chain(WindowActivation::restore(id))
    }

    pub(super) fn call_fullscreen(&mut self, action: crate::calls::Message<'_>) -> Task<Message> {
        let Some(effect) = self.call_panel.grid.update(action) else {
            return Task::none();
        };
        if effect.enabled {
            self.call_panel.reveal_toolbar();
        } else {
            self.call_panel.clear_toolbar();
        }
        self.apply_main_mode(effect.enabled)
    }

    pub(super) fn apply_main_mode(&self, fullscreen: bool) -> Task<Message> {
        self.window.map_or_else(Task::none, |id| {
            window::set_mode(
                id,
                if fullscreen {
                    window::Mode::Fullscreen
                } else {
                    window::Mode::Windowed
                },
            )
        })
    }
}
