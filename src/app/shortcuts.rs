use super::{Action, Campfire};
use eframe::egui;

impl Campfire {
    pub(super) fn poll_global_shortcuts(&mut self, context: &egui::Context) {
        let talk = self.active_talk_shortcut();
        let Ok(registration) = &mut self.global_shortcuts else {
            return;
        };
        registration.configure(&self.settings.global_shortcuts, talk);
        for action in registration.actions(context) {
            use crate::global_shortcuts::Action as GlobalAction;
            if matches!(action, GlobalAction::Fullscreen | GlobalAction::Chat) {
                context.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                context.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                context.send_viewport_cmd(egui::ViewportCommand::Focus);
            }
            self.actions.push(match action {
                GlobalAction::Mute => Action::ToggleMute,
                GlobalAction::Deafen => Action::ToggleDeafen,
                GlobalAction::Fullscreen => Action::ToggleFull,
                GlobalAction::Chat => Action::ToggleCallChat,
            });
        }
    }

    pub(super) fn active_talk_shortcut(&self) -> Option<crate::talk_shortcut::TalkShortcut> {
        self.settings
            .push_to_talk
            .then_some(self.settings.talk_shortcut)
    }

    pub(super) fn handle_application_shortcuts(&mut self, interface: &mut egui::Ui) {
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
            return;
        }
        if self.all_history.is_open() {
            return;
        }
        if interface.input_mut(|input| Shortcut::SearchAll.take(input, talk_shortcut)) {
            self.open_all_history();
            return;
        }
        if self.room.id.is_some()
            && interface.input_mut(|input| Shortcut::Search.take(input, talk_shortcut))
        {
            self.settings.show_call_chat = true;
            self.chat.history_search.open();
        }
        if self.chat.history_search.is_open() {
            return;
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
    }
}
