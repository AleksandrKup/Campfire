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
    Updating,
    AwaitingHistory,
    Confirmed,
}

impl ExitRequest {
    // The updater may still fail while waiting for history to be written.
    // Keep the normal tray controls until the user explicitly asks to exit.
    pub(super) fn allows_tray(request: Option<Self>) -> bool {
        matches!(request, None | Some(Self::Updating))
    }

    pub(super) fn hide_on_close(
        request: &mut Option<Self>,
        tray: &mut super::Visibility,
        close_to_tray: bool,
    ) -> bool {
        if !Self::allows_tray(*request) {
            return false;
        }
        if tray.hide_on_close(close_to_tray) {
            return true;
        }
        // A real close survives InstallFailed and still checks unsaved history.
        *request = Some(Self::Checking);
        false
    }

    pub(super) fn on_update(
        request: &mut Option<Self>,
        status: campfire_application::updates::Status,
    ) {
        use campfire_application::updates::Status;
        match status {
            Status::InstallerStarted => {
                request.get_or_insert(Self::Updating);
            }
            Status::InstallFailed if *request == Some(Self::Updating) => *request = None,
            _ => {}
        }
    }

    fn may_finish_changes(self, busy: bool, state: HistoryWriteState) -> bool {
        !busy
            || self == Self::Confirmed
            || matches!(state, HistoryWriteState::Full | HistoryWriteState::Retrying)
    }

    fn after_history_check(self, state: HistoryWriteState) -> Self {
        match (self, state) {
            (Self::Confirmed, _) | (_, HistoryWriteState::Idle) => Self::Confirmed,
            // New traffic may arrive between the last idle check and the helper starting.
            (Self::Updating, _) => Self::Updating,
            (_, HistoryWriteState::Retrying | HistoryWriteState::Full) => Self::AwaitingHistory,
            (_, HistoryWriteState::Writing) => self,
        }
    }
}

#[test]
fn installer_wait_keeps_tray_recovery_and_respects_explicit_window_close() {
    use ExitRequest::{AwaitingHistory, Checking, Updating};
    use campfire_application::updates::Status;

    let mut tray = super::Visibility::default();
    tray.set_can_hide(true);
    tray.set_available(true);
    let mut exit = None;
    ExitRequest::on_update(&mut exit, Status::InstallerStarted);
    assert!(ExitRequest::hide_on_close(&mut exit, &mut tray, true));
    assert_eq!(exit, Some(Updating));
    assert!(tray.is_hidden() && ExitRequest::allows_tray(exit));
    assert!(tray.set_available(false) && ExitRequest::allows_tray(exit));
    assert_eq!(tray.show(false), window::Mode::Windowed);
    ExitRequest::on_update(&mut exit, Status::InstallFailed);
    assert!(exit.is_none() && !tray.is_hidden());

    for (available, close_to_tray) in [(true, false), (false, true)] {
        tray.set_available(available);
        let mut exit = Some(Updating);
        assert!(!ExitRequest::hide_on_close(
            &mut exit,
            &mut tray,
            close_to_tray
        ));
        ExitRequest::on_update(&mut exit, Status::InstallFailed);
        assert_eq!(exit, Some(Checking));
        exit = exit.map(|request| request.after_history_check(HistoryWriteState::Full));
        tray.set_available(true);
        assert!(!ExitRequest::hide_on_close(&mut exit, &mut tray, true));
        assert_eq!(exit, Some(AwaitingHistory));
        assert!(!tray.is_hidden());
    }
}

#[test]
fn exit_preserves_queued_history_until_recovered_or_explicitly_discarded() {
    use ExitRequest::{AwaitingHistory, Checking, Confirmed, Updating};
    use HistoryWriteState::{Full, Idle, Retrying, Writing};
    use campfire_application::updates::Status;

    assert!(!Checking.may_finish_changes(true, Writing));
    assert!(!Checking.may_finish_changes(true, Idle));
    assert!(Checking.may_finish_changes(true, Retrying));
    assert!(Checking.may_finish_changes(true, Full));
    assert!(Confirmed.may_finish_changes(true, Full));
    assert!(!AwaitingHistory.may_finish_changes(true, Idle));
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

    let mut exit = None;
    ExitRequest::on_update(&mut exit, Status::InstallerStarted);
    assert_eq!(exit, Some(Updating));
    for pending in [Writing, Retrying, Full] {
        assert_eq!(Updating.after_history_check(pending), Updating);
    }
    assert_eq!(Updating.after_history_check(Idle), Confirmed);
    ExitRequest::on_update(&mut exit, Status::InstallFailed);
    assert_eq!(exit, None);
    for explicit in [Checking, AwaitingHistory, Confirmed] {
        let mut exit = Some(explicit);
        ExitRequest::on_update(&mut exit, Status::InstallerStarted);
        ExitRequest::on_update(&mut exit, Status::InstallFailed);
        assert_eq!(exit, Some(explicit));
    }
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
            && !self.call_panel.layout_pending
            && self.drafts.flush(&mut self.workspace, true) != Err(QueueUnavailable::Full)
        {
            let history = self.workspace.history_write_state();
            // All four acknowledgements may wait on the same stalled archive.
            // Keep waiting on a healthy writer, but let the user decide on errors.
            let pending_chat = self.sending
                || self.reactions.is_busy()
                || self.files.is_sending()
                || self.chat_actions.is_busy();
            if !request.may_finish_changes(pending_chat, history) {
                return Task::none();
            }
            match request.after_history_check(history) {
                ExitRequest::Checking | ExitRequest::Updating => return Task::none(),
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
        // Focus alone cannot recover a hidden native window. A repeated
        // activation must be able to retry the actual show operation.
        let mode = self
            .tray_visibility
            .show(self.call_panel.grid.is_fullscreen());
        window::set_mode(id, mode).chain(WindowActivation::restore(id))
    }

    pub(super) fn call_fullscreen(&mut self, action: crate::calls::Message<'_>) -> Task<Message> {
        if self.call_panel.update_fullscreen(action) {
            self.apply_main_mode()
        } else {
            Task::none()
        }
    }

    pub(super) fn apply_main_mode(&self) -> Task<Message> {
        let mode = self
            .tray_visibility
            .mode(self.call_panel.grid.is_fullscreen());
        if mode == window::Mode::Hidden {
            return Task::none();
        }
        self.window
            .map_or_else(Task::none, |id| window::set_mode(id, mode))
    }
}
