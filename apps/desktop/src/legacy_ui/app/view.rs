use super::{Action, Campfire};
use crate::file_drop::PendingFiles;
use crate::localization::tr;
use crate::ui::controls::{self, Icon};
use crate::ui::keyboard::{self, Panel};
use eframe::egui::{self, Color32, Vec2};
use std::time::Instant;

impl Campfire {
    pub(super) fn view(&mut self, interface: &mut egui::Ui) -> Option<PendingFiles> {
        #[cfg(test)]
        {
            self.main_ui_frames += 1;
        }
        let panel_direction = self.handle_application_shortcuts(interface);
        let room = self
            .room
            .id
            .as_deref()
            .filter(|_| self.room.handle.is_some())
            .map(|room_id| (room_id, self.room.name.as_str(), self.chat.channel));
        let room_open = room.is_some();
        if let Some(status) = self.file_drop.receive(interface.ctx(), room) {
            self.status = status;
        }
        if !self.missed_calls_dialog
            && self.call.selection.is_none()
            && self.contact_removal.is_none()
            && self.friend_request.is_none()
            && !self.settings_dialog
            && !self.room_dialog
            && self.profile_card.is_none()
            && !self.chat.history_search.is_open()
            && !self.chat.attachments.is_open()
            && !self.chat.pinned_messages_open
            && self.room.admission_requests.is_empty()
            && !egui::Popup::is_any_open(interface.ctx())
            && interface.input(|input_state| input_state.key_pressed(egui::Key::Escape))
            && !self.chat.media_picker.close_panel()
            && self.chat.reply_to.take().is_none()
        {
            if self.call_presentation.is_fullscreen() {
                self.actions.push(Action::ToggleFull);
            } else {
                self.update_call_presentation(super::call_presentation::Message::ClearFocus);
                self.close_share_dialog();
                self.invite_dialog = false;
            }
        }
        if self.call_presentation.is_fullscreen() {
            let (activity, hovering_toolbar, pointer_held) = interface.input(|input| {
                (
                    input.pointer.delta() != Vec2::ZERO
                        || input.pointer.any_pressed()
                        || input.events.iter().any(|event| {
                            matches!(
                                event,
                                egui::Event::Key { pressed: true, .. }
                                    | egui::Event::Text(_)
                                    | egui::Event::MouseWheel { .. }
                            )
                        }),
                    input.pointer.hover_pos().is_some_and(|position| {
                        self.fullscreen_controls
                            .toolbar_rectangle
                            .is_some_and(|rectangle| rectangle.contains(position))
                    }),
                    input.pointer.any_down(),
                )
            });
            let keep_visible = hovering_toolbar
                || pointer_held
                || egui::Popup::is_any_open(interface.ctx())
                || interface.ctx().egui_wants_keyboard_input()
                || self.share_dialog
                || self.settings_dialog
                || self.message_changes.has_dialog()
                || self.profile_card.is_some()
                || self.invite_dialog
                || self.room_dialog
                || self.file_drop.pending.is_some()
                || self.chat.history_search.is_open()
                || self.all_history.is_open()
                || self.chat.attachments.is_open()
                || self.chat.pinned_messages_open
                || self.call.incoming_call.is_some()
                || self.call.selection.is_some()
                || self.friend_request.is_some()
                || self.contact_removal.is_some();
            let controls_visible =
                self.fullscreen_controls
                    .visible(Instant::now(), activity, keep_visible);
            egui::CentralPanel::default()
                .frame(egui::Frame::new().fill(Color32::BLACK).inner_margin(10))
                .show(interface, |interface| {
                    self.draw_call_stage(interface, interface.available_size());
                });
            if controls_visible {
                let toolbar = egui::Area::new(egui::Id::new("full_controls"))
                    .anchor(egui::Align2::CENTER_BOTTOM, [0.0, -14.0])
                    .order(egui::Order::Foreground)
                    .movable(false)
                    .show(interface.ctx(), |interface| {
                        egui::Frame::new()
                            .fill(Color32::from_black_alpha(225))
                            .corner_radius(10)
                            .inner_margin(10)
                            .show(interface, |interface| {
                                interface.set_width(720.0);
                                interface.horizontal(|interface| {
                                    if controls::icon_button(
                                        interface,
                                        Icon::Back,
                                        false,
                                        tr!(back_to_chat),
                                    )
                                    .clicked()
                                    {
                                        self.actions.push(Action::ToggleFull);
                                    }
                                    self.call_controls(interface);
                                });
                            });
                    });
                self.fullscreen_controls.toolbar_rectangle = Some(toolbar.response.rect);
            } else if interface.input(|input| input.pointer.hover_pos().is_some()) {
                interface.ctx().set_cursor_icon(egui::CursorIcon::None);
            }
        } else {
            let rail_rectangle = self.draw_room_rail(interface);
            let show_members =
                self.settings.show_members && self.room.id.is_some() && !self.friends_page;
            let (channel_rectangle, channel_maximum) =
                self.draw_channel_sidebar(interface, show_members);
            let members = show_members.then(|| self.member_list(interface));
            let content_rectangle = self.main_content(interface);
            self.resize_sidebar(interface, channel_rectangle, channel_maximum, true);
            if let Some((rectangle, maximum)) = members {
                self.resize_sidebar(interface, rectangle, maximum, false);
            }
            if let Some(direction) = panel_direction {
                let mut panels = vec![
                    (Panel::Rooms, rail_rectangle),
                    (Panel::Channels, channel_rectangle),
                    (Panel::Content, content_rectangle),
                ];
                if let Some((rectangle, _)) = members {
                    panels.push((Panel::Members, rectangle));
                }
                keyboard::cycle_panels(interface.ctx(), direction, &panels);
            }
        }
        self.dialogs(interface.ctx());
        self.draw_direct_chat(interface.ctx());
        if !self.settings_dialog
            && !self.room_dialog
            && !self.message_changes.has_dialog()
            && !self.invite_dialog
            && !self.share_dialog
            && self.call.incoming_call.is_none()
            && self.friend_request.is_none()
            && self.file_drop.pending.is_none()
            && !self.chat.attachments.is_open()
            && !self.chat.history_search.is_open()
            && self.profile_card.is_none()
            && !self.chat.pinned_messages_open
        {
            self.draw_admission_request(interface.ctx());
        }
        if !self.settings_dialog
            && !self.room_dialog
            && !self.message_changes.has_dialog()
            && !self.invite_dialog
            && !self.share_dialog
            && self.call.incoming_call.is_none()
            && self.friend_request.is_none()
            && self.file_drop.pending.is_none()
            && !self.chat.attachments.is_open()
            && !self.chat.history_search.is_open()
            && self.profile_card.is_none()
        {
            self.show_pinned_messages(interface.ctx());
        }
        if !self.settings_dialog
            && self.call.incoming_call.is_none()
            && self.friend_request.is_none()
            && self.file_drop.pending.is_none()
            && let Some(room_id) = &self.room.id
            && let Some(message_key) = self.chat.attachments.show(
                interface.ctx(),
                &self.chat.messages,
                &mut self.chat.media_picker,
                &self.paths.files,
                &self.room.own_id,
                self.chat
                    .timeline
                    .index
                    .is_some()
                    .then_some((&self.history_storage, room_id.as_str())),
            )
        {
            self.actions.push(Action::JumpToMessage {
                room_id: room_id.clone(),
                message_key,
            });
        }
        if self.call.incoming_call.is_none()
            && self.friend_request.is_none()
            && let Some((room_id, message_key)) = self.all_history.show(
                interface.ctx(),
                &self.history_storage,
                self.room.id.as_deref(),
            )
        {
            self.actions.push(Action::JumpToMessage {
                room_id,
                message_key,
            });
        }
        if let Some((room_id, message_key)) = self.chat.history_search.show(
            interface.ctx(),
            self.room
                .id
                .as_deref()
                .map(|room_id| (room_id, self.room.name.as_str())),
            &self.chat.messages,
            self.chat
                .timeline
                .index
                .is_some()
                .then_some(&self.history_storage),
        ) {
            self.actions.push(Action::JumpToMessage {
                room_id,
                message_key,
            });
        }
        let pending_files = self.file_drop.show(interface.ctx(), room_open);
        if self.missed_calls_dialog
            && self.call.incoming_call.is_none()
            && self.friend_request.is_none()
            && self.settings.missed_calls.show(interface.ctx())
        {
            self.missed_calls_dialog = false;
        }
        pending_files
    }
}
