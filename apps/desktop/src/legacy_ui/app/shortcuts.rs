use super::{Action, Campfire};
use crate::ui::keyboard::Direction;
use eframe::egui;

#[cfg(all(test, windows))]
mod tests;

impl Campfire {
    pub(super) fn poll_global_shortcuts(&mut self, context: &egui::Context) {
        let talk = self.active_talk_shortcut();
        let actions = match &mut self.global_shortcuts {
            Ok(registration) => {
                registration.configure(&self.settings.global_shortcuts, talk);
                registration.actions(context)
            }
            Err(_) => return,
        };
        for action in actions {
            use crate::global_shortcuts::Action as GlobalAction;
            if matches!(action, GlobalAction::Fullscreen | GlobalAction::Chat) {
                context.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                context.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                context.send_viewport_cmd(egui::ViewportCommand::Focus);
            }
            match action {
                GlobalAction::Mute => self.toggle_microphone(),
                GlobalAction::Deafen => self.toggle_output(),
                GlobalAction::Fullscreen => self.actions.push(Action::ToggleFull),
                GlobalAction::Chat => self.actions.push(Action::ToggleCallChat),
                GlobalAction::Overlay => self.toggle_game_overlay(),
            }
        }
    }

    pub(super) fn active_talk_shortcut(&self) -> Option<crate::talk_shortcut::TalkShortcut> {
        self.settings
            .push_to_talk
            .then_some(self.settings.talk_shortcut)
    }

    pub(super) fn handle_application_shortcuts(
        &mut self,
        interface: &mut egui::Ui,
    ) -> Option<Direction> {
        use crate::application_shortcuts::{self, Shortcut};

        let talk_shortcut = self.active_talk_shortcut();
        let scale = interface.input_mut(|input| {
            application_shortcuts::interface_scale(
                input,
                talk_shortcut,
                self.settings.interface_scale,
            )
        });
        self.set_interface_scale(interface.ctx(), scale);
        if interface.input_mut(|input| Shortcut::Fullscreen.take(input, None)) {
            self.actions.push(Action::ToggleFull);
        }
        if self.message_changes.has_dialog()
            || self.settings_dialog
            || self.call.selection.is_some()
            || self.profile_card.is_some()
            || self.chat.attachments.is_open()
            || self.chat.pinned_messages_open
            || self.room_dialog
            || !self.room.admission_requests.is_empty()
            || self.share_dialog
            || self.invite_dialog
            || self.file_drop.pending.is_some()
            || self.missed_calls_dialog
            || self.call.incoming_call.is_some()
            || self.friend_request.is_some()
            || self.contact_removal.is_some()
            || egui::Popup::is_any_open(interface.ctx())
        {
            return None;
        }
        if self.all_history.is_open() {
            return None;
        }
        if interface.input_mut(|input| Shortcut::SearchAll.take(input, talk_shortcut)) {
            self.open_all_history();
            return None;
        }
        if self.room.id.is_some()
            && interface.input_mut(|input| Shortcut::Search.take(input, talk_shortcut))
        {
            self.settings.show_call_chat = true;
            self.chat.history_search.open();
        }
        if self.chat.history_search.is_open() {
            return None;
        }
        if interface.input_mut(|input| Shortcut::Settings.take(input, talk_shortcut)) {
            self.settings_dialog = true;
        }
        for (shortcut, action) in [
            (Shortcut::Mute, Action::ToggleMute),
            (Shortcut::Deafen, Action::ToggleDeafen),
        ] {
            if interface.input_mut(|input| shortcut.take(input, talk_shortcut)) {
                self.actions.push(action);
            }
        }
        if self.call_presentation.is_fullscreen() || self.settings_dialog {
            return None;
        }
        interface.input_mut(|input| {
            if Shortcut::NextPanel.take(input, talk_shortcut) {
                Some(Direction::Next)
            } else if Shortcut::PreviousPanel.take(input, talk_shortcut) {
                Some(Direction::Previous)
            } else {
                None
            }
        })
    }
}
