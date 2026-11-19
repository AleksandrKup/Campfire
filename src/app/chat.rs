use super::{Action, Campfire};
use crate::network::{self, Command};
use crate::ui_bits::{
    self as interface_components, ACCENT, BACKGROUND_COLOR, Icon, MUTED, SURFACE,
};
use eframe::egui::{self, Color32, RichText};
use std::collections::HashMap;
use std::time::{Duration, Instant};

impl Campfire {
    pub(super) fn send_message(&mut self) {
        if self.draft.trim().is_empty() && self.chat_media.selected().is_none() {
            return;
        }
        if self.draft.trim_end().len() > network::MAX_CHAT_MESSAGE_BYTES {
            self.status = "Сообщение слишком длинное. Сократи текст или отправь его файлом".into();
            return;
        }
        if let Some(handle) = &self.handle {
            match handle.commands.try_send(Command::Text {
                text: self.draft.trim_end().to_owned(),
                media: self.chat_media.selected().cloned(),
                reply_to: self.reply_to.clone(),
            }) {
                Ok(()) => {
                    self.draft.clear();
                    self.reply_to = None;
                    self.chat_media.clear_selection();
                    self.chat_media.close_panel();
                    self.remember_draft();
                }
                Err(_) => self.status = "Сообщение не отправлено. Проверь соединение".into(),
            }
        }
    }

    pub(super) fn remember_draft(&mut self) {
        if let Some(room_id) = &self.room_id
            && self.settings.drafts.remember(room_id, &self.draft)
        {
            self.settings_changed_at = Some(Instant::now());
        }
    }

    pub(super) fn draw_chat(&mut self, interface: &mut egui::Ui) {
        egui::Panel::bottom("composer")
            .frame(egui::Frame::new().fill(BACKGROUND_COLOR).inner_margin(9))
            .show(interface, |interface| {
                let room_ready = self.room_id.is_some();
                egui::Frame::new()
                    .fill(interface_components::CONTROL_SURFACE)
                    .corner_radius(13)
                    .inner_margin(6)
                    .show(interface, |interface| {
                        if let Some(reference) = &self.reply_to {
                            let original = self
                                .messages
                                .iter()
                                .find(|message| reference.points_to(&message.author, &message.id));
                            if crate::chat_replies::show_draft(interface, original) {
                                self.reply_to = None;
                            }
                        }
                        self.chat_media.show_selection(interface);
                        interface.horizontal(|interface| {
                            if interface
                                .add_enabled_ui(room_ready, |interface| {
                                    interface_components::toolbar_icon(
                                        interface,
                                        Icon::Plus,
                                        false,
                                        false,
                                        "Прикрепить файл",
                                    )
                                    .clicked()
                                })
                                .inner
                            {
                                self.actions.push(Action::Attach);
                            }
                            let tools_width = 3.0 * (34.0 + interface.spacing().item_spacing.x);
                            let editor_width =
                                (interface.available_width() - tools_width).max(80.0);
                            let response = interface
                                .add_enabled_ui(room_ready, |interface| {
                                    interface.add(interface_components::message_editor(
                                        &mut self.draft,
                                        editor_width,
                                    ))
                                })
                                .inner;
                            if response.changed() {
                                self.remember_draft();
                            }
                            let can_send = room_ready
                                && (!self.draft.trim().is_empty()
                                    || self.chat_media.selected().is_some());
                            if can_send
                                && response.has_focus()
                                && interface.input(|input| {
                                    input.key_pressed(egui::Key::Enter) && !input.modifiers.shift
                                })
                            {
                                self.actions.push(Action::Send);
                            }
                            if let Some(emoji) = interface
                                .add_enabled_ui(room_ready, |interface| {
                                    self.chat_media.show_toolbar(interface)
                                })
                                .inner
                            {
                                if self.draft.len() + emoji.len() <= network::MAX_CHAT_MESSAGE_BYTES
                                {
                                    self.draft.push_str(emoji);
                                    self.remember_draft();
                                }
                                response.request_focus();
                            }
                            if interface
                                .add_enabled_ui(can_send, |interface| {
                                    interface_components::toolbar_icon(
                                        interface,
                                        Icon::Send,
                                        false,
                                        true,
                                        "Отправить · Enter",
                                    )
                                    .clicked()
                                })
                                .inner
                            {
                                self.actions.push(Action::Send);
                                response.request_focus();
                            }
                        });
                    });
            });
        egui::ScrollArea::vertical()
            .stick_to_bottom(self.message_scroll_target.is_none())
            .auto_shrink([false, false])
            .show(interface, |interface| {
                let can_reply = self.room_id.is_some() && self.handle.is_some();
                if self.messages.is_empty() {
                    interface.add_space(25.0);
                    interface.heading("Добро пожаловать в #общий");
                    interface.label(
                        RichText::new(
                            "Начало вашей переписки. Здесь можно отправлять сообщения и файлы.",
                        )
                        .color(MUTED),
                    );
                    interface.add_space(20.0);
                }
                let mut originals = HashMap::new();
                if self.messages.iter().any(|message| message.reply_to.is_some()) {
                    originals.extend(self.messages.iter().map(|message| {
                        ((message.author.as_str(), message.id.as_str()), message)
                    }));
                }
                for message in &self.messages {
                    interface.add_space(self.settings.chat_density.message_gap());
                    let highlight = self.message_highlight.as_ref().is_some_and(|(id, time)| {
                        id == &message.id && time.elapsed() < Duration::from_secs(6)
                    });
                    let row = egui::Frame::new()
                        .fill(if highlight {
                            Color32::from_rgb(59, 48, 31)
                        } else {
                            Color32::TRANSPARENT
                        })
                        .inner_margin(self.settings.chat_density.message_margin())
                        .show(interface, |interface| {
                            if let Some(reference) = &message.reply_to {
                                let original = originals.get(&reference.key()).copied();
                                if crate::chat_replies::show_original(interface, original)
                                    && let (Some(room_id), Some(original)) = (&self.room_id, original)
                                {
                                    self.actions.push(Action::JumpToMessage {
                                        room_id: room_id.clone(),
                                        message_id: original.id.clone(),
                                    });
                                }
                            }
                            crate::chat_layout::show_message(
                                interface,
                                self.settings.chat_density,
                                message,
                                can_reply,
                                |interface| {
                                    if let Some(media) = &message.media {
                                        self.chat_media.show_message(interface, &message.id, media);
                                    }
                                    if let Some(file) = &message.attachment {
                                        egui::Frame::new()
                                            .fill(SURFACE)
                                            .corner_radius(10)
                                            .inner_margin(12)
                                            .show(interface, |interface| {
                                                interface
                                                    .label(RichText::new(&file.name).color(ACCENT));
                                                let size = if file.size < 1024 {
                                                    format!("{} Б", file.size)
                                                } else if file.size < 1_048_576 {
                                                    format!("{:.1} КБ", file.size as f64 / 1024.0)
                                                } else if file.size < 1_073_741_824 {
                                                    format!(
                                                        "{:.2} МБ",
                                                        file.size as f64 / 1_048_576.0
                                                    )
                                                } else {
                                                    format!(
                                                        "{:.2} ГБ",
                                                        file.size as f64 / 1_073_741_824.0
                                                    )
                                                };
                                                interface.label(
                                                    RichText::new(size).size(11.0).color(MUTED),
                                                );
                                                if let Some(path) = self.downloaded.get(&file.id) {
                                                    if interface
                                                        .small_button("Показать в папке")
                                                        .clicked()
                                                    {
                                                        self.actions
                                                            .push(Action::Reveal(path.clone()));
                                                    }
                                                    if crate::file_transfer::verification_button(interface, self.file_verifications.get(&file.id))
                                                        && let Some(handle) = &self.handle
                                                        && handle.commands.try_send(Command::VerifyFile(file.clone())).is_ok()
                                                    {
                                                        self.file_verifications.insert(file.id.clone(), crate::file_transfer::VerificationStatus::Checking);
                                                    }
                                                } else if message.author == self.own_id {
                                                    interface.small("Отправленный файл");
                                                } else if crate::file_transfer::download_button(
                                                    interface,
                                                    self.downloads.get(&file.id),
                                                ) && let Some(handle) = &self.handle
                                                {
                                                    let _ = handle.commands.try_send(
                                                        Command::Download {
                                                            peer: message.author.clone(),
                                                            attachment: file.clone(),
                                                        },
                                                    );
                                                }
                                            });
                                    }
                                },
                            )
                        });
                    if row.inner {
                        self.actions.push(Action::ReplyTo(
                            crate::chat_replies::ReplyReference::to_message(message),
                        ));
                    }
                    if self.message_scroll_target.as_ref() == Some(&message.id) {
                        row.response.scroll_to_me(Some(egui::Align::Center));
                        self.message_scroll_target = None;
                    }
                }
            });
    }
}
