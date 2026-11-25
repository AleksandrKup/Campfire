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
            self.chat.timeline.pin_previews.clear();
            return;
        }
        let Some(room_id) = self.chat.history_room.clone() else {
            self.chat.pinned_messages_open = false;
            return;
        };
        let shared = self.chat.shared_pins_selected;
        let creator = self.is_room_creator();
        let shared_available = self.room.id.as_deref() == Some(room_id.as_str());
        let pins: Vec<_> = if shared {
            let mut decisions: Vec<_> = self
                .room
                .shared_pins
                .iter()
                .filter(|pin| pin.pinned && shared_available)
                .collect();
            decisions.sort_by(|left, right| {
                right
                    .issued_at
                    .cmp(&left.issued_at)
                    .then_with(|| left.key.cmp(&right.key))
            });
            decisions
                .into_iter()
                .map(|pin| crate::chat::pins::PinnedMessage {
                    room_id: room_id.clone(),
                    key: pin.key.clone(),
                })
                .collect()
        } else {
            self.settings
                .pinned_messages
                .in_room(&room_id)
                .cloned()
                .collect()
        };
        let mut close = false;
        self.chat.timeline.pin_previews.clear();
        let mention_names = self.mention_names();
        let modal = crate::ui::dialog::modal(egui::Id::new("pinned_messages"))
            .frame(crate::ui::dialog::frame(20))
            .show(context, |interface| {
                interface.set_width((context.content_rect().width() - 70.0).clamp(250.0, 620.0));
                interface.heading("Закреплённые сообщения");
                interface.horizontal(|interface| {
                    interface.selectable_value(&mut self.chat.shared_pins_selected, true, "Общие");
                    interface.selectable_value(&mut self.chat.shared_pins_selected, false, "Мои");
                });
                interface.label(if shared { "Общие закрепления изменяет создатель комнаты. Оригиналы берутся из истории этого ПК." } else { "Личные закрепления видны только вам и сохраняются на этом ПК." });
                if shared && !shared_available { interface.weak("Войдите в комнату, чтобы получить её общие закрепления."); }
                if pins.is_empty() {
                    interface.label(if shared { "Общих закреплений пока нет." } else { "Нажмите правой кнопкой на сообщение → Закрепить для себя." });
                }
                egui::ScrollArea::vertical()
                    .max_height((context.content_rect().height() - 240.0).max(80.0))
                    .show(interface, |interface| {
                        for pin in pins {
                            interface.push_id(&pin.key, |interface| {
                                let message = pin.resolve(&self.chat.messages);
                                let available = self.chat.timeline.index.as_ref().map_or(
                                    message.is_some(),
                                    |index| index.row(&pin.key).is_some_and(|row| !row.deleted),
                                );
                                if available && interface.is_rect_visible(egui::Rect::from_min_size(
                                    interface.next_widget_position(), egui::vec2(1.0, 30.0),
                                )) {
                                    self.chat.timeline.pin_previews.push(pin.key.clone());
                                    if message.is_none() {
                                        interface.ctx().request_repaint();
                                    }
                                }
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
                                    for file in message.files() {
                                        interface.label(format!("Файл: {}", file.name));
                                    }
                                    if message.media.is_some() {
                                        interface.small("Медиавложение");
                                    }
                                } else if available {
                                    interface.weak("Сообщение в локальной истории");
                                } else {
                                    interface.colored_label(
                                        theme::muted_text_color(),
                                        "Сообщение удалено или отсутствует в локальной истории",
                                    );
                                    interface.small(format!("Автор: {} · Сообщение: {}", pin.key.author(), pin.key.id()));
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
                                    if (!shared || creator) && interface.button("Снять закрепление").clicked() {
                                        self.actions.push(if shared { Action::SetSharedPin { room_id: room_id.clone(), key: pin.key.clone(), pinned: false } } else { Action::SetMessagePinned { room_id: room_id.clone(), key: pin.key.clone(), pinned: false } });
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
