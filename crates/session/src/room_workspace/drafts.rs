use super::Controller;
use crate::profile_settings;
use campfire_application::{
    chat::drafts::RoomDraftSnapshot, room::RoomEvent, room::notice::Notice,
};

impl Controller {
    pub(super) fn remember_drafts(&mut self, room_id: String, drafts: RoomDraftSnapshot) {
        let previous_channel = self
            .settings
            .selected_text_channels
            .get(&room_id)
            .copied()
            .unwrap_or_default();
        let selected = drafts.selected;
        self.drafts_need_write |= self.settings.drafts.remember_room(&room_id, drafts);
        if selected != previous_channel {
            self.settings
                .selected_text_channels
                .insert(room_id, selected);
            self.drafts_need_write = true;
        }
    }

    pub(super) fn persist_drafts(&mut self) {
        if !self.drafts_need_write {
            return;
        }
        match profile_settings::save(&self.paths.settings, &self.settings) {
            Ok(()) => self.drafts_need_write = false,
            Err(error) => {
                eprintln!("chat drafts: {error:#}");
                self.output
                    .send(RoomEvent::Status(Notice::SettingsSaveFailed));
            }
        }
    }
}
