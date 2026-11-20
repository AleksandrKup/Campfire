use super::{Action, Campfire};
use crate::chat::MessageKey;
use crate::ui::{controls, theme};
use eframe::egui;

impl Campfire {
    pub(super) fn set_message_pinned(
        &mut self,
        room_id: &str,
        key: MessageKey,
        pinned: bool,
    ) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.chat.history_room.as_deref() == Some(room_id),
            "Комната изменилась. Откройте закрепления нужной комнаты"
        );
        if pinned {
            anyhow::ensure!(
                self.chat
                    .messages
                    .iter()
                    .any(|message| key.matches(message) && !message.is_deleted()),
                "Сообщение удалено или отсутствует в локальной истории"
            );
        }
        let previous = self.settings.pinned_messages.clone();
        self.settings.pinned_messages.set(room_id, key, pinned)?;
        if let Err(error) =
            crate::storage::save_json(&self.paths.settings.join("settings.json"), &self.settings)
        {
            self.settings.pinned_messages = previous;
            return Err(error.context("Не удалось сохранить закрепление"));
        }
        Ok(())
    }

    pub(super) fn show_pinned_messages(&mut self, context: &egui::Context) {
        if !self.chat.pinned_messages_open {
            return;
        }
        let Some(room_id) = self.chat.history_room.clone() else {
            self.chat.pinned_messages_open = false;
            return;
        };
        let pins: Vec<_> = self
            .settings
            .pinned_messages
            .in_room(&room_id)
            .cloned()
            .collect();
        let mut close = false;
        let mention_names = self.mention_names();
        let modal = egui::Modal::new(egui::Id::new("pinned_messages"))
            .frame(
                egui::Frame::new()
                    .fill(theme::background_color())
                    .corner_radius(14)
                    .inner_margin(20),
            )
            .show(context, |interface| {
                interface.set_width((context.content_rect().width() - 70.0).clamp(250.0, 620.0));
                interface.heading("Мои закрепления");
                interface.label("Закрепления видны только вам и сохраняются на этом ПК.");
                if pins.is_empty() {
                    interface.label("Нажмите правой кнопкой на сообщение → Закрепить для себя.");
                }
                egui::ScrollArea::vertical()
                    .max_height((context.content_rect().height() - 240.0).max(80.0))
                    .show(interface, |interface| {
                        for pin in pins {
                            interface.push_id(&pin.key, |interface| {
                                let message = pin.resolve(&self.chat.messages);
                                let available = message.is_some();
                                if let Some(message) = message {
                                    let timestamp = crate::ui::message_time::format_message_time(
                                        message.timestamp,
                                        jiff::tz::TimeZone::system(),
                                    );
                                    interface.label(
                                        egui::RichText::new(format!(
                                            "{} · #{} · {timestamp}",
                                            message.name,
                                            message.channel.label()
                                        ))
                                        .strong(),
                                    );
                                    let preview: String = crate::chat::mentions::display_text(
                                        &message.text,
                                        &mention_names,
                                    )
                                    .chars()
                                    .take(240)
                                    .collect();
                                    if !preview.is_empty() {
                                        interface.label(preview);
                                    }
                                    if let Some(file) = &message.attachment {
                                        interface.label(format!("Файл: {}", file.name));
                                    }
                                    if message.media.is_some() {
                                        interface.small("Медиавложение");
                                    }
                                } else {
                                    interface.colored_label(
                                        theme::muted_text_color(),
                                        "Сообщение удалено или отсутствует в локальной истории",
                                    );
                                }
                                interface.horizontal(|interface| {
                                    if interface
                                        .add_enabled(available, egui::Button::new("К сообщению"))
                                        .clicked()
                                    {
                                        self.actions.push(Action::JumpToMessage {
                                            room_id: room_id.clone(),
                                            message_key: pin.key.clone(),
                                        });
                                        close = true;
                                    }
                                    if interface.button("Снять закрепление").clicked()
                                    {
                                        self.actions.push(Action::SetMessagePinned {
                                            room_id: room_id.clone(),
                                            key: pin.key.clone(),
                                            pinned: false,
                                        });
                                    }
                                });
                                interface.separator();
                            });
                        }
                    });
                close |= interface.add(controls::primary_button("Закрыть")).clicked();
            });
        if close || modal.should_close() {
            self.chat.pinned_messages_open = false;
        }
    }
}
