use super::{Action, Campfire};
use crate::networking::room::Invite;
use crate::ui::controls::{self, Icon};
use crate::ui::theme::{BACKGROUND_COLOR, MUTED, SIDEBAR_COLOR};
use eframe::egui::{self, Color32, RichText, Vec2};

impl Campfire {
    pub(super) fn main_content(&mut self, interface: &mut egui::Ui) {
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(BACKGROUND_COLOR).inner_margin(0))
            .show(interface, |interface| {
                egui::Panel::top("chat_header")
                    .exact_size(58.0)
                    .frame(egui::Frame::new().fill(SIDEBAR_COLOR).inner_margin(8))
                    .show(interface, |interface| {
                        interface.horizontal(|interface| {
                            controls::paint_icon(
                                interface.painter(),
                                interface.cursor().min + egui::vec2(13.0, 15.0),
                                Icon::Chat,
                                MUTED,
                            );
                            interface.add_space(32.0);
                            interface.vertical(|interface| {
                                interface.spacing_mut().item_spacing.y = 1.0;
                                let title = if self.friends_page {
                                    "Друзья"
                                } else if self.room.id.is_none() {
                                    "Главная"
                                } else {
                                    "# общий"
                                };
                                interface.label(RichText::new(title).strong().size(18.0));
                                if !self.friends_page && !self.room.name.is_empty() {
                                    interface
                                        .label(
                                            RichText::new(
                                                self.room.name.chars().take(20).collect::<String>(),
                                            )
                                            .color(MUTED)
                                            .size(12.0),
                                        )
                                        .on_hover_text(&self.room.name);
                                }
                            });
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
                                            "Показать / скрыть участников",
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
                                            "Пригласить друга",
                                        )
                                        .clicked()
                                    {
                                        self.invite_dialog = true;
                                    }
                                    if self.room.id.is_some()
                                        && interface
                                            .add(controls::primary_button("Позвонить"))
                                            .clicked()
                                    {
                                        self.actions.push(Action::CallRoom);
                                    }
                                    if self.room.id.is_some()
                                        && !self.friends_page
                                        && interface.button("Вложения").clicked()
                                    {
                                        self.chat.attachments.open();
                                    }
                                    if self.room.id.is_some()
                                        && controls::toolbar_icon(
                                            interface,
                                            Icon::Search,
                                            self.chat.history_search.is_open(),
                                            false,
                                            "Поиск в истории · Ctrl+F",
                                        )
                                        .clicked()
                                    {
                                        self.chat.history_search.open();
                                    }
                                },
                            );
                        });
                    });
                if !self.status.is_empty() {
                    egui::Frame::new()
                        .fill(Color32::from_rgb(67, 49, 35))
                        .inner_margin(8)
                        .show(interface, |interface| {
                            interface.horizontal(|interface| {
                                interface.label(&self.status);
                                if interface.small_button("Закрыть").clicked() {
                                    self.status.clear();
                                }
                            });
                        });
                }
                if self.friends_page {
                    self.draw_friend_list(interface);
                    return;
                }
                if self.room.handle.is_none() {
                    let offset = ((interface.available_height() - 200.0) * 0.44).max(16.0);
                    interface.add_space(offset);
                    interface.vertical_centered(|interface| {
                        interface.add(
                            egui::Image::new(&self.brand).fit_to_exact_size(Vec2::splat(48.0)),
                        );
                        interface.add_space(6.0);
                        interface.label(RichText::new("Собирайтесь у костра").strong().size(32.0));
                        interface.label(
                            RichText::new("Создайте комнату или войдите по приглашению.")
                                .color(MUTED),
                        );
                        interface.add_space(6.0);
                        if interface
                            .add(controls::primary_button("Добавить комнату"))
                            .clicked()
                        {
                            self.room_dialog = true;
                        }
                    });
                    return;
                }
                let call_active = self.voice_page
                    || self.call.in_voice
                    || self
                        .room
                        .members
                        .iter()
                        .any(|member| member.presence.sharing || member.presence.voice);
                if call_active {
                    let height = (interface.available_height() * 0.52).clamp(190.0, 480.0);
                    egui::Panel::top("call_stage")
                        .exact_size(height + 49.0)
                        .frame(
                            egui::Frame::new()
                                .fill(Color32::from_rgb(5, 5, 7))
                                .inner_margin(8),
                        )
                        .resizable(true)
                        .show(interface, |interface| {
                            let space = egui::vec2(
                                interface.available_width(),
                                (interface.available_height() - 47.0).max(80.0),
                            );
                            self.draw_call_stage(interface, space);
                            interface.add_space(5.0);
                            self.call_controls(interface);
                        });
                }
                egui::Frame::new()
                    .inner_margin(10)
                    .show(interface, |interface| self.draw_chat(interface));
            });
    }

    pub(super) fn dialogs(&mut self, context: &egui::Context) {
        if self.call.incoming_call.is_none()
            && self.friend_request.is_none()
            && self
                .profile_card
                .as_ref()
                .is_some_and(|profile| profile.show(context))
        {
            self.profile_card = None;
        }
        self.incoming_dialogs(context);
        self.outgoing_call_dialog(context);
        if self.room_dialog {
            self.draw_room_entry(context);
        }
        if self.invite_dialog {
            let mut open = true;
            egui::Window::new("Пригласить друзей")
                .open(&mut open)
                .collapsible(false)
                .default_width(440.0)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(context, |interface| {
                    interface.label(format!("Комната «{}»", self.room.name));
                    interface.label("Отправь это приглашение своим друзьям");
                    interface.label(if Invite::parse(&self.room.invite_output).is_ok_and(|invite| invite.version == 2) {
                        "Новый ключ сможет войти после подтверждения создателя. Допуск для прямых соединений действует семь дней и обновляется при входе через создателя."
                    } else {
                        "Старая комната: приглашение даёт вход без подтверждения. Чтобы подтверждать новые ключи, создайте новую комнату."
                    });
                    let mut code = self.room.invite_output.clone();
                    interface.add(
                        egui::TextEdit::multiline(&mut code)
                            .desired_rows(4)
                            .desired_width(f32::INFINITY),
                    );
                    if interface.button("Скопировать приглашение").clicked() {
                        context.copy_text(self.room.invite_output.clone());
                        self.status = "Приглашение скопировано".into();
                    }
                });
            self.invite_dialog &= open;
        }
        if self.share_dialog {
            let mut open = true;
            egui::Window::new("Демонстрация экрана")
                .open(&mut open)
                .collapsible(false)
                .default_width(480.0)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(context, |interface| {
                    interface.label("Что показать друзьям?");
                    if self.sources.is_empty() {
                        interface.label(if self.source_loading.is_some() {
                            "Ищем экраны и окна…"
                        } else {
                            "Нет доступных экранов или окон"
                        });
                    } else {
                        egui::ComboBox::from_id_salt("share_source")
                            .width(430.0)
                            .selected_text(&self.sources[self.selected_source].0)
                            .show_ui(interface, |interface| {
                                for (source_index, (name, _)) in self.sources.iter().enumerate() {
                                    interface.selectable_value(
                                        &mut self.selected_source,
                                        source_index,
                                        name,
                                    );
                                }
                            });
                        interface.add_space(10.0);
                        interface.label("Частота кадров");
                        interface.horizontal(|interface| {
                            interface.selectable_value(
                                &mut self.settings.screen_frames_per_second,
                                30,
                                "30 кадров/с",
                            );
                            interface.selectable_value(
                                &mut self.settings.screen_frames_per_second,
                                60,
                                "60 кадров/с",
                            );
                        });
                        interface.add(
                            egui::Slider::new(
                                &mut self.settings.screen_megabits_per_second,
                                5..=100,
                            )
                            .text("Мбит/с"),
                        );
                        interface.label(
                            RichText::new("Исходное разрешение до 4K — без уменьшения")
                                .color(MUTED),
                        );
                        interface.checkbox(
                            &mut self.settings.share_audio,
                            "Передавать звук демонстрации",
                        );
                        interface.add_space(12.0);
                        if interface.button("Начать трансляцию").clicked() {
                            self.actions.push(Action::StartShare);
                        }
                    }
                });
            self.share_dialog &= open;
        }
        if self.settings_dialog {
            self.draw_settings(context);
        }
        if !self.settings_dialog {
            self.microphone_check.take();
        }
    }
}
