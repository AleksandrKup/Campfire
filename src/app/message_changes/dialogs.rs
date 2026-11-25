use super::super::{Action, Campfire};
use crate::localization::tr;
use crate::{chat::revisions::MessageOperation, networking::room::MAX_CHAT_MESSAGE_BYTES};
use eframe::egui::{self, RichText};

impl Campfire {
    pub(in crate::app) fn draw_message_change_dialogs(&mut self, context: &egui::Context) {
        if self.call.incoming_call.is_some()
            || self.friend_request.is_some()
            || self.file_drop.pending.is_some()
            || self.settings_dialog
        {
            return;
        }
        let talk_shortcut = self.active_talk_shortcut();
        let mut close_edit = false;
        if let Some(form) = &mut self.message_changes.editing {
            let modal = crate::ui::dialog::modal(egui::Id::new("message_edit")).show(
                context,
                |interface| {
                    interface.set_width(
                        520.0_f32.min((context.content_rect().width() - 48.0).max(200.0)),
                    );
                    interface.heading(tr!(edit_message));
                    interface.label(tr!(the_edit_will_be_sent_to_members_currently_connected));
                    let field = interface
                        .add_enabled_ui(!form.saving, |interface| {
                            let width = interface.available_width();
                            let editor = egui::TextEdit::multiline(&mut form.text)
                                .desired_width(width)
                                .desired_rows(6)
                                .char_limit(MAX_CHAT_MESSAGE_BYTES);
                            crate::ui::controls::bounded_editor(
                                interface,
                                "message_edit_scroll",
                                width,
                                (context.content_rect().height() - 300.0).clamp(80.0, 240.0),
                                editor,
                            )
                            .inner
                            .response
                        })
                        .inner;
                    if form.focus_text {
                        field.request_focus();
                        form.focus_text = false;
                    }
                    if form.text.len() > MAX_CHAT_MESSAGE_BYTES {
                        interface
                            .colored_label(crate::ui::theme::danger_color(), tr!(message_too_long));
                    }
                    if let Some(error) = &form.error {
                        interface.colored_label(crate::ui::theme::danger_color(), error);
                    }
                    if form.saving {
                        interface.label(tr!(saving_edit));
                    }
                    let shortcut = !form.saving
                        && interface.input_mut(|input| {
                            crate::application_shortcuts::Shortcut::SaveEditedMessage
                                .take(input, talk_shortcut)
                        });
                    interface.horizontal(|interface| {
                        let save = interface
                            .add_enabled(
                                !form.saving && form.text.len() <= MAX_CHAT_MESSAGE_BYTES,
                                egui::Button::new(tr!(save)),
                            )
                            .clicked();
                        if save || shortcut {
                            self.actions.push(Action::SubmitMessageChange {
                                room_id: form.room_id.clone(),
                                key: form.key.clone(),
                                operation: MessageOperation::Edit {
                                    text: form.text.trim_end().into(),
                                },
                            });
                        }
                        if interface
                            .add_enabled(!form.saving, egui::Button::new(tr!(cancel)))
                            .clicked()
                        {
                            close_edit = true;
                        }
                        interface.small(tr!(ctrl_enter_to_save));
                    });
                },
            );
            if modal.should_close() && !form.saving {
                close_edit = true;
            }
        }
        if close_edit {
            self.message_changes.editing = None;
        }

        let mut close_delete = false;
        if let Some(form) = &mut self.message_changes.deleting {
            let modal = crate::ui::dialog::modal(egui::Id::new("message_delete")).show(
                context,
                |interface| {
                    interface.set_width(
                        480.0_f32.min((context.content_rect().width() - 48.0).max(200.0)),
                    );
                    interface.heading(tr!(delete_message_2));
                    interface.label(tr!(a_deletion_marker_will_replace_the_message_this_action));
                    interface.label(tr!(
                        connected_members_receive_the_deletion_files_they_already_downloaded
                    ));
                    if let Some(error) = &form.error {
                        interface.colored_label(crate::ui::theme::danger_color(), error);
                    }
                    if form.saving {
                        interface.label(tr!(saving_deletion));
                    }
                    interface.horizontal(|interface| {
                        if interface
                            .add_enabled(
                                !form.saving,
                                egui::Button::new(
                                    RichText::new(tr!(delete_2))
                                        .color(crate::ui::theme::danger_color()),
                                ),
                            )
                            .clicked()
                        {
                            self.actions.push(Action::SubmitMessageChange {
                                room_id: form.room_id.clone(),
                                key: form.key.clone(),
                                operation: MessageOperation::Delete,
                            });
                        }
                        if interface
                            .add_enabled(!form.saving, egui::Button::new(tr!(cancel)))
                            .clicked()
                        {
                            close_delete = true;
                        }
                    });
                },
            );
            if modal.should_close() && !form.saving {
                close_delete = true;
            }
        }
        if close_delete {
            self.message_changes.deleting = None;
        }
    }
}
