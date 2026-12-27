use super::{MainWindow, Message, appearance, window_geometry};
use crate::WindowActivation;
use campfire_application::{
    history::HistoryWriteState, profile::preferences::Appearance, room::RoomWorkspace,
    session::QueueUnavailable,
};
use iced::{Task, window};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum ExitRequest {
    Checking,
    AwaitingHistory,
    Confirmed,
}

impl ExitRequest {
    fn may_finish_changes(self, busy: bool, state: HistoryWriteState) -> bool {
        !busy
            || self == Self::Confirmed
            || matches!(state, HistoryWriteState::Full | HistoryWriteState::Retrying)
    }

    fn after_history_check(self, state: HistoryWriteState) -> Self {
        match (self, state) {
            (Self::Confirmed, _) | (_, HistoryWriteState::Idle) => Self::Confirmed,
            (_, HistoryWriteState::Retrying | HistoryWriteState::Full) => Self::AwaitingHistory,
            (_, HistoryWriteState::Writing) => self,
        }
    }
}

#[test]
fn exit_preserves_queued_history_until_recovered_or_explicitly_discarded() {
    use ExitRequest::{AwaitingHistory, Checking, Confirmed};
    use HistoryWriteState::{Full, Idle, Retrying, Writing};

    assert!(!Checking.may_finish_changes(true, Writing));
    assert!(!Checking.may_finish_changes(true, Idle));
    assert!(Checking.may_finish_changes(true, Retrying));
    assert!(Confirmed.may_finish_changes(true, Writing));
    assert_eq!(Checking.after_history_check(Idle), Confirmed);
    assert_eq!(Checking.after_history_check(Writing), Checking);
    for failure in [Retrying, Full] {
        assert_eq!(Checking.after_history_check(failure), AwaitingHistory);
        assert_eq!(
            AwaitingHistory.after_history_check(failure),
            AwaitingHistory
        );
        assert_eq!(Confirmed.after_history_check(failure), Confirmed);
    }
    assert_eq!(
        AwaitingHistory.after_history_check(Writing),
        AwaitingHistory
    );
    assert_eq!(AwaitingHistory.after_history_check(Idle), Confirmed);
}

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
        let Some(request) = self.close_request else {
            return Task::none();
        };
        self.screen_share.flush_volumes(&mut self.workspace, true);
        if !self.screen_share.has_pending_volume_save()
            && !self.settings.is_writing()
            && !self.overlay.needs_poll()
            && !self.startup_changing
            && !self.library_pending
            && !self.geometry_pending
            && !self.sending
            && !self.reactions.is_busy()
            && !self.files.is_sending()
            && !self.call_panel.layout_pending
            && self.drafts.flush(&mut self.workspace, true) != Err(QueueUnavailable::Full)
        {
            let history = self.workspace.history_write_state();
            if !request.may_finish_changes(self.chat_actions.is_busy(), history) {
                return Task::none();
            }
            match request.after_history_check(history) {
                ExitRequest::Checking => return Task::none(),
                ExitRequest::AwaitingHistory => {
                    if request == ExitRequest::AwaitingHistory {
                        return Task::none();
                    }
                    self.close_request = Some(ExitRequest::AwaitingHistory);
                    self.chat_web.close();
                    return self.restore_main();
                }
                ExitRequest::Confirmed => {}
            }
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
        self.geometry_dirty = false;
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
        self.call_panel.toolbar_visible = effect.enabled;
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
