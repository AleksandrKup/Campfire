use super::{Action, Campfire};
use crate::chat::MessageKey;
use crate::chat::channels::label as channel_label;
use crate::localization::tr;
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
            tr!(the_room_changed_open_the_pins_in_the_desired)
        );
        if pinned {
            anyhow::ensure!(
                self.chat
                    .messages
                    .iter()
                    .any(|message| key.matches(message) && !message.is_deleted()),
                tr!(message_was_deleted_or_is_missing_from_local_history)
            );
        }
        let previous = self.settings.pinned_messages.clone();
        self.settings.pinned_messages.set(room_id, key, pinned)?;
        if let Err(error) = crate::profile_settings::save(&self.paths.settings, &self.settings) {
            self.settings.pinned_messages = previous;
            return Err(error.context(tr!(could_not_save_pin)));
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
                interface.heading(tr!(pinned_messages));
                interface.horizontal(|interface| {
                    interface.selectable_value(
                        &mut self.chat.shared_pins_selected,
                        true,
                        tr!(shared),
                    );
                    interface.selectable_value(
                        &mut self.chat.shared_pins_selected,
                        false,
                        tr!(mine),
                    );
                });
                interface.label(if shared {
                    tr!(the_room_owner_manages_shared_pins_original_messages_come)
                } else {
                    tr!(personal_pins_are_visible_only_to_you_and_are)
                });
                if shared && !shared_available {
                    interface.weak(tr!(join_the_room_to_retrieve_its_shared_pins));
                }
                if pins.is_empty() {
                    interface.label(if shared {
                        tr!(no_shared_pins_yet)
                    } else {
                        tr!(right_click_a_message_and_choose_pin_for_myself)
                    });
                }
                egui::ScrollArea::vertical()
                    .max_height((context.content_rect().height() - 240.0).max(80.0))
                    .show(interface, |interface| {
                        for pin in pins {
                            interface.push_id(&pin.key, |interface| {
                                let message = pin.resolve(&self.chat.messages);
                                let available = self
                                    .chat
                                    .timeline
                                    .index
                                    .as_ref()
                                    .map_or(message.is_some(), |index| {
                                        index.row(&pin.key).is_some_and(|row| !row.deleted)
                                    });
                                if available
                                    && interface.is_rect_visible(egui::Rect::from_min_size(
                                        interface.next_widget_position(),
                                        egui::vec2(1.0, 30.0),
                                    ))
                                {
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
                                            channel_label(message.channel)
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
                                        interface.label(tr!(file, file.name));
                                    }
                                    if message.media.is_some() {
                                        interface.small(tr!(media_attachment));
                                    }
                                } else if available {
                                    interface.weak(tr!(message_in_local_history));
                                } else {
                                    interface.colored_label(
                                        theme::muted_text_color(),
                                        tr!(message_was_deleted_or_is_missing_from_local_history),
                                    );
                                    interface.small(tr!(
                                        author_message,
                                        pin.key.author(),
                                        pin.key.id()
                                    ));
                                }
                                interface.horizontal(|interface| {
                                    if interface
                                        .add_enabled(
                                            available,
                                            egui::Button::new(tr!(go_to_message)),
                                        )
                                        .clicked()
                                    {
                                        self.actions.push(Action::JumpToMessage {
                                            room_id: room_id.clone(),
                                            message_key: pin.key.clone(),
                                        });
                                        close = true;
                                    }
                                    if (!shared || creator)
                                        && interface.button(tr!(unpin)).clicked()
                                    {
                                        self.actions.push(if shared {
                                            Action::SetSharedPin {
                                                room_id: room_id.clone(),
                                                key: pin.key.clone(),
                                                pinned: false,
                                            }
                                        } else {
                                            Action::SetMessagePinned {
                                                room_id: room_id.clone(),
                                                key: pin.key.clone(),
                                                pinned: false,
                                            }
                                        });
                                    }
                                });
                                interface.separator();
                            });
                        }
                    });
                close |= interface
                    .add(controls::primary_button(tr!(close)))
                    .clicked();
            });
        if close || modal.should_close() {
            self.chat.pinned_messages_open = false;
        }
    }
}
