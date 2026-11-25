use super::{Action, Campfire};
use crate::chat::channels::label as channel_label;
use crate::localization::tr;
use crate::ui::controls::{self, Icon};
use crate::ui::keyboard::{Panel, menu};
use crate::ui::theme::{background_color, muted_text_color, sidebar_color};
use eframe::egui::{self, Color32, RichText};
use std::time::Instant;

impl Campfire {
    pub(super) fn call_chat_is_visible(&self) -> bool {
        self.settings.show_call_chat || !self.call_stage_is_active()
    }

    fn call_stage_is_active(&self) -> bool {
        self.voice_page
            || self.call.in_voice
            || self
                .room
                .members
                .iter()
                .any(|member| member.presence.sharing || member.presence.voice)
    }

    pub(super) fn main_content(&mut self, interface: &mut egui::Ui) -> egui::Rect {
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(background_color()).inner_margin(0))
            .show(interface, |interface| {
                egui::Panel::top("chat_header")
                    .exact_size(58.0)
                    .frame(egui::Frame::new().fill(sidebar_color()).inner_margin(8))
                    .show(interface, |interface| {
                        interface.horizontal(|interface| {
                            controls::paint_icon(
                                interface.painter(),
                                interface.cursor().min + egui::vec2(13.0, 15.0),
                                Icon::Chat,
                                muted_text_color(),
                            );
                            interface.add_space(32.0);
                            let compact_toolbar = interface.available_width() < 680.0;
                            let toolbar_width = if self.room.id.is_some() {
                                if compact_toolbar { 168.0 } else { 430.0 }
                            } else if self.room.handle.is_some() {
                                42.0
                            } else {
                                0.0
                            };
                            let title_width =
                                (interface.available_width() - toolbar_width - 8.0).max(40.0);
                            interface.allocate_ui_with_layout(
                                egui::vec2(title_width, 42.0),
                                egui::Layout::top_down(egui::Align::Min),
                                |interface| {
                                    interface.spacing_mut().item_spacing.y = 1.0;
                                    let channel_title = format!(
                                        "# {}",
                                        channel_label(self.chat.channel).to_lowercase()
                                    );
                                    let title = if self.friends_page {
                                        tr!(friends)
                                    } else if self.room.id.is_none() {
                                        tr!(home)
                                    } else {
                                        &channel_title
                                    };
                                    Panel::Content.heading(
                                        interface,
                                        RichText::new(title).strong().size(18.0),
                                    );
                                    if !self.friends_page && !self.room.name.is_empty() {
                                        interface
                                            .add(
                                                egui::Label::new(
                                                    RichText::new(&self.room.name)
                                                        .color(muted_text_color())
                                                        .size(12.0),
                                                )
                                                .truncate(),
                                            )
                                            .on_hover_text(&self.room.name);
                                    }
                                },
                            );
                            interface.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |interface| {
                                    if self.room.id.is_some()
                                        && !self.friends_page
                                        && controls::toolbar_icon(
                                            interface,
                                            Icon::People,
                                            self.settings.show_members,
                                            false,
                                            tr!(toggle_member_list),
                                        )
                                        .clicked()
                                    {
                                        self.settings.show_members = !self.settings.show_members;
                                    }
                                    if self.room.handle.is_some()
                                        && controls::toolbar_icon(
                                            interface,
                                            Icon::Invite,
                                            false,
                                            false,
                                            tr!(invite_a_friend),
                                        )
                                        .clicked()
                                    {
                                        self.invite_dialog = true;
                                    }
                                    if self.room.id.is_some() && compact_toolbar {
                                        let menu = controls::toolbar_icon(
                                            interface,
                                            Icon::More,
                                            false,
                                            false,
                                            tr!(call_and_attachments),
                                        );
                                        let popup = egui::Popup::menu(&menu);
                                        menu::button(&menu, popup, |interface| {
                                            if interface.button(tr!(call_room_members)).clicked() {
                                                self.actions.push(Action::CallRoom);
                                                interface.close();
                                            }
                                            if !self.friends_page
                                                && interface.button(tr!(my_pins)).clicked()
                                            {
                                                self.chat.pinned_messages_open = true;
                                                interface.close();
                                            }
                                            if !self.friends_page
                                                && interface.button(tr!(room_attachments)).clicked()
                                            {
                                                self.chat.attachments.open();
                                                interface.close();
                                            }
                                        });
                                    }
                                    if self.room.id.is_some()
                                        && !compact_toolbar
                                        && interface
                                            .add(controls::primary_button(tr!(call)))
                                            .clicked()
                                    {
                                        self.actions.push(Action::CallRoom);
                                    }
                                    if self.room.id.is_some()
                                        && !compact_toolbar
                                        && !self.friends_page
                                        && interface.button(tr!(attachments)).clicked()
                                    {
                                        self.chat.attachments.open();
                                    }
                                    if self.room.id.is_some()
                                        && !compact_toolbar
                                        && !self.friends_page
                                        && interface.button(tr!(pins)).clicked()
                                    {
                                        self.chat.pinned_messages_open = true;
                                    }
                                    if self.room.id.is_some()
                                        && controls::toolbar_icon(
                                            interface,
                                            Icon::Search,
                                            self.chat.history_search.is_open(),
                                            false,
                                            tr!(search_history_ctrl_f),
                                        )
                                        .clicked()
                                    {
                                        self.chat.history_search.open();
                                    }
                                },
                            );
                        });
                    });
                if !self.status.is_empty()
                    && crate::ui::status_banner::show(interface, &self.status)
                {
                    self.status.clear();
                }
                if self.friends_page {
                    self.draw_friend_list(interface);
                    return;
                }
                if self.room.handle.is_none() {
                    let offset = ((interface.available_height() - 200.0) * 0.44).max(16.0);
                    interface.add_space(offset);
                    interface.vertical_centered(|interface| {
                        crate::ui::campfire::show(interface, self.settings.reduced_motion);
                        interface.add_space(6.0);
                        interface.label(
                            RichText::new(tr!(gather_around_the_campfire))
                                .strong()
                                .size(32.0),
                        );
                        interface.label(
                            RichText::new(tr!(create_a_room_or_join_with_an_invite))
                                .color(muted_text_color()),
                        );
                        interface.add_space(6.0);
                        if interface
                            .add(controls::primary_button(tr!(add_a_room)))
                            .clicked()
                        {
                            self.room_dialog = true;
                        }
                    });
                    return;
                }
                let call_active = self.call_stage_is_active();
                if call_active {
                    if interface
                        .checkbox(&mut self.settings.show_call_chat, tr!(show_call_chat))
                        .changed()
                    {
                        self.settings_changed_at = Some(Instant::now());
                    }
                    let height = if self.settings.show_call_chat {
                        (interface.available_height() * 0.52).clamp(190.0, 480.0)
                    } else {
                        (interface.available_height() - 49.0).max(80.0)
                    };
                    egui::Panel::top("call_stage")
                        .exact_size(height + 49.0)
                        .frame(
                            egui::Frame::new()
                                .fill(Color32::from_rgb(5, 5, 7))
                                .inner_margin(8),
                        )
                        .resizable(true)
                        .show(interface, |interface| {
                            egui::Panel::bottom("call_stage_controls")
                                .resizable(false)
                                .show_separator_line(false)
                                .frame(egui::Frame::NONE)
                                .show(interface, |interface| self.call_controls(interface));
                            self.draw_call_stage(interface, interface.available_size());
                        });
                }
                if !call_active || self.settings.show_call_chat {
                    egui::Frame::new()
                        .inner_margin(10)
                        .show(interface, |interface| self.draw_chat(interface));
                }
            })
            .response
            .rect
    }

    pub(super) fn dialogs(&mut self, context: &egui::Context) {
        self.draw_contact_removal(context);
        if self.call.incoming_call.is_none()
            && self.friend_request.is_none()
            && self.show_profile_card(context)
        {
            self.profile_card = None;
        }
        self.incoming_dialogs(context);
        self.outgoing_call_dialog(context);
        self.draw_call_selection(context);
        if self.room_dialog {
            self.draw_room_entry(context);
        }
        if self.invite_dialog {
            self.draw_invitation_dialog(context);
        }
        if self.share_dialog {
            self.draw_share_settings(context);
        }
        if self.settings_dialog {
            self.draw_settings(context);
        }
        self.draw_message_change_dialogs(context);
        if !self.settings_dialog {
            self.microphone_check.take();
        }
    }
}
