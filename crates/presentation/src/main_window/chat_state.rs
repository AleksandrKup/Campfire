use super::{MainWindow, Message, RoomTransition, history_search, navigation, timeline};
use campfire_application::{
    chat::history_search::Scope, chat::history_search::SearchRoom,
    chat::room_files::Destination as FileDestination, room::RoomRequest, room::RoomWorkspace,
    room::TextChannel,
};
use iced::{Task, window};

impl<Workspace: RoomWorkspace, Exporter> MainWindow<Workspace, Exporter> {
    pub(super) fn select_channel(&mut self, channel: TextChannel) {
        self.call_panel.voice_page = false;
        if self.drafts.channel() != channel {
            self.timeline.clear();
            self.chat_actions.clear_reply();
            self.chat_media.clear_selection();
            self.chat_mentions.close();
            self.drafts.select(channel);
            self.refresh_message_context();
            if let Some(room) = &self.room {
                self.files.set_destination(Some(FileDestination {
                    room_id: room.id.clone(),
                    session_id: room.session_id,
                    channel,
                }));
            }
        }
    }

    pub(super) fn refresh_message_context(&mut self) {
        if self.room.is_some() && self.transition.is_none() {
            self.chat_actions.refresh_context(
                self.timeline.content_revision(),
                self.timeline
                    .rows(&self.messages)
                    .iter()
                    .filter(|entry| entry.message.channel == self.drafts.channel())
                    .map(|entry| &entry.message),
                &mut self.workspace,
            );
        }
    }

    pub(super) fn go_to_message(&mut self, jump: timeline::Jump) {
        if self.room.as_ref().is_some_and(|room| room.id == jump.room) {
            self.contacts.close_page();
            self.overlay.reveal_chat();
            self.select_channel(jump.channel);
            timeline::jump(self, jump.target, jump.channel);
        } else if self.can_change_room() && self.saved.iter().any(|room| room.id == jump.room) {
            self.open(RoomRequest::Saved(jump.room.clone()));
            if self.transition == Some(RoomTransition::Opening) {
                self.pending_jump = Some(jump);
            }
        } else {
            self.status = Some(crate::localization::tr!(timeline_unavailable).into());
        }
    }

    pub(super) fn mark_read(&mut self, room: String, channel: Option<TextChannel>) {
        let selection = (room, channel);
        if self.read_pending.as_ref() != Some(&selection)
            && self
                .workspace
                .mark_read(selection.0.clone(), selection.1)
                .is_ok()
        {
            self.read_pending = Some(selection);
        }
    }

    pub(super) fn mark_visible_chat(&mut self) {
        if !self.focused
            || self.tray_visibility.is_hidden()
            || !self.room_input_available()
            || self.transition.is_some()
            || !self.call_chat_visible()
            || self.history_search.is_open()
            || self.chat_media.is_open()
            || !self.timeline.window_visible_at_bottom()
        {
            return;
        }
        let channel = self.drafts.channel();
        if let Some(room) = self.room.as_ref().filter(|room| !room.private_call)
            && self
                .unread
                .get(&room.id)
                .is_some_and(|unread| unread.channel(channel).count != 0)
        {
            self.mark_read(room.id.clone(), Some(channel));
        }
    }

    pub(super) fn accepts_dropped_files(&self, id: window::Id) -> bool {
        self.window == Some(id)
            && self.room.is_some()
            && self.call_chat_visible()
            && self.transition.is_none()
            && self.panels_are_closed()
            && !self.room_entry.is_open()
            && !self.room_management.open
            && self.profile_card.is_none()
            && !self.chat_web.is_open()
            && self.call_panel.selection.is_none()
            && !self.chat_actions.dialog_open()
            && self.files.accepts_drop()
    }

    pub(super) fn panels_are_closed(&self) -> bool {
        !self.settings.is_open() && !self.contacts.is_open() && !self.screen_share.dialog_open()
    }

    pub(super) fn history_search_placement(&self) -> Option<history_search::Placement> {
        self.history_search.is_open().then(|| {
            let width = self.window_width / self.settings.interface_preferences().scale.factor();
            history_search::Placement::for_workspace(
                width
                    - navigation::RAIL_WIDTH
                    - self.channels_width()
                    - 2.0 * navigation::DIVIDER_WIDTH,
            )
        })
    }

    pub(super) fn open_history(&mut self, all_rooms: bool) -> Task<Message> {
        self.quality_open = false;
        let scope = if all_rooms {
            Scope::All(
                self.saved
                    .iter()
                    .map(|room| SearchRoom {
                        id: room.id.clone(),
                        name: room.title.clone(),
                    })
                    .collect(),
            )
        } else if let Some(room) = &self.room {
            Scope::Room(SearchRoom {
                id: room.id.clone(),
                name: room.title.clone(),
            })
        } else {
            return Task::none();
        };
        if !all_rooms {
            self.overlay.reveal_chat();
        }
        self.history_search.open(scope).map(Message::HistorySearch)
    }

    pub(super) fn can_edit_composer(&self) -> bool {
        self.room_input_available()
            && self.call_chat_visible()
            && self.room.is_some()
            && self.transition.is_none()
            && !self.sending
    }

    pub(super) fn can_send(&self) -> bool {
        self.can_edit_composer()
            && (!self.drafts.text().trim().is_empty() || self.chat_media.has_selection())
    }
}
