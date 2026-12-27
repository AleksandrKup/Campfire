use super::{MainWindow, RoomTransition, Status, chat_actions, reactions, room_management};
use campfire_application::{
    room::RoomError, room::RoomRequest, room::RoomWorkspace, room::notice::Notice,
};

impl<Workspace: RoomWorkspace, Exporter> MainWindow<Workspace, Exporter> {
    pub(super) fn can_change_room(&self) -> bool {
        self.transition.is_none()
            && !self.library_pending
            && !self.sending
            && !self.voice_pending
            && !self.chat_actions.is_busy()
            && !self.reactions.is_busy()
            && !self.files.is_sending()
    }

    pub(super) fn room_input_available(&self) -> bool {
        self.room_controls_available() && !self.files.dialog_open()
    }

    // Dropping another attachment is valid in the file selection dialog.
    // Other modal windows and call menus block both drops and room actions.
    pub(super) fn room_controls_available(&self) -> bool {
        self.close_request.is_none()
            && !self.call_panel.dialog_or_menu_open()
            && !self.chat_web.is_open()
            && !self.room_entry.is_open()
            && !self.room_management.open
            && self.profile_card.is_none()
            && self.panels_are_closed()
            && !self.chat_actions.dialog_open()
    }

    pub(super) fn open(&mut self, request: RoomRequest) {
        let result = self
            .drafts
            .flush(&mut self.workspace, true)
            .map_err(RoomError::Queue)
            .and_then(|()| self.workspace.open(request));
        match result {
            Ok(()) => {
                self.transition = Some(RoomTransition::Opening);
                self.status = Status::notice(Notice::Connecting, self.copy.room_status);
            }
            Err(error) => self.show_open_error(error),
        }
    }

    pub(super) fn show_open_error(&mut self, error: RoomError) {
        let message = Status::error(error, self.copy.room_status);
        if self.room_entry.is_open() {
            self.status = None;
            self.room_entry.show_error(message);
        } else {
            self.status = Some(message);
        }
    }

    pub(super) fn leave(&mut self) {
        let result = self
            .drafts
            .flush(&mut self.workspace, true)
            .map_err(RoomError::Queue)
            .and_then(|()| self.workspace.leave());
        match result {
            Ok(()) => {
                self.transition = Some(RoomTransition::Leaving);
                self.room_entry.dismiss();
            }
            Err(error) => self.show_open_error(error),
        }
    }

    pub(super) fn clear_room(&mut self) {
        self.pending_jump = None;
        self.timeline.clear();
        self.room_management = room_management::Panel::default();
        self.quality_open = false;
        self.quality = Default::default();
        self.profile_card = None;
        self.room = None;
        self.history_search.room_changed(None);
        self.members = Default::default();
        self.member_avatars.clear();
        self.messages.clear();
        self.chat_media.reset();
        self.chat_mentions.close();
        self.chat_actions = chat_actions::State::default();
        self.reactions = reactions::Controls::default();
        self.files.set_destination(None);
        self.sending = false;
        self.reset_room_call_state();
    }

    pub(super) fn notice_text(&self) -> Option<&str> {
        self.screen_share
            .notice()
            .or_else(|| self.status.as_ref().map(Status::text))
    }
}
