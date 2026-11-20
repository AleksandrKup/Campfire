use super::{Action, Campfire};
use crate::media::screen::ShareResolution;
use crate::ui::controls::{self, Icon};
use crate::ui::keyboard::{Panel, menu};
use crate::ui::theme::{background_color, muted_text_color, sidebar_color};
use eframe::egui::{self, Color32, RichText, Vec2};
use std::time::Instant;

fn share_resolution_label(resolution: ShareResolution) -> String {
    match resolution.maximum_size() {
        Some(size) => format!("До {}×{}", size.width, size.height),
        None => "Исходное (до 4K)".into(),
    }
}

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
                                    let channel_title =
                                        format!("# {}", self.chat.channel.label().to_lowercase());
                                    let title = if self.friends_page {
                                        "Друзья"
                                    } else if self.room.id.is_none() {
                                        "Главная"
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
                                    if self.room.id.is_some() && compact_toolbar {
                                        let menu = controls::toolbar_icon(
                                            interface,
                                            Icon::More,
                                            false,
                                            false,
                                            "Звонок и вложения",
                                        );
                                        let popup = egui::Popup::menu(&menu);
                                        menu::button(&menu, popup, |interface| {
                                            if interface.button("Позвонить в комнате").clicked()
                                            {
                                                self.actions.push(Action::CallRoom);
                                                interface.close();
                                            }
                                            if !self.friends_page
                                                && interface.button("Мои закрепления").clicked()
                                            {
                                                self.chat.pinned_messages_open = true;
                                                interface.close();
                                            }
                                            if !self.friends_page
                                                && interface.button("Вложения комнаты").clicked()
                                            {
                                                self.chat.attachments.open();
                                                interface.close();
                                            }
                                        });
                                    }
                                    if self.room.id.is_some()
                                        && !compact_toolbar
                                        && interface
                                            .add(controls::primary_button("Позвонить"))
                                            .clicked()
                                    {
                                        self.actions.push(Action::CallRoom);
                                    }
                                    if self.room.id.is_some()
                                        && !compact_toolbar
                                        && !self.friends_page
                                        && interface.button("Вложения").clicked()
                                    {
                                        self.chat.attachments.open();
                                    }
                                    if self.room.id.is_some()
                                        && !compact_toolbar
                                        && !self.friends_page
                                        && interface.button("Закрепления").clicked()
                                    {
                                        self.chat.pinned_messages_open = true;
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
                        interface.add(
                            egui::Image::new(&self.brand).fit_to_exact_size(Vec2::splat(48.0)),
                        );
                        interface.add_space(6.0);
                        interface.label(RichText::new("Собирайтесь у костра").strong().size(32.0));
                        interface.label(
                            RichText::new("Создайте комнату или войдите по приглашению.")
                                .color(muted_text_color()),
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
                let call_active = self.call_stage_is_active();
                if call_active {
                    if interface
                        .checkbox(&mut self.settings.show_call_chat, "Показывать чат звонка")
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
                            let space = egui::vec2(
                                interface.available_width(),
                                (interface.available_height() - 47.0).max(80.0),
                            );
                            self.draw_call_stage(interface, space);
                            interface.add_space(5.0);
                            self.call_controls(interface);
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
            && self
                .profile_card
                .as_ref()
                .is_some_and(|profile| profile.show(context))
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
            let mut open = true;
            let replacing = self.sharing.is_some();
            let title = if replacing {
                "Смена источника"
            } else {
                "Демонстрация экрана"
            };
            let submit = if replacing {
                "Сменить источник"
            } else {
                "Начать трансляцию"
            };
            egui::Window::new(title)
                .id(egui::Id::new("screen_share_source"))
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
                        let previous_source = self.selected_source;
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
                        if previous_source != self.selected_source {
                            self.share_preview.take();
                        }
                        self.draw_share_preview(interface);
                        interface.add_space(10.0);
                        interface.label("Разрешение трансляции");
                        egui::ComboBox::from_id_salt("share_resolution")
                            .width(180.0)
                            .selected_text(share_resolution_label(self.settings.screen_resolution))
                            .show_ui(interface, |interface| {
                                for resolution in ShareResolution::OPTIONS {
                                    interface.selectable_value(
                                        &mut self.settings.screen_resolution,
                                        resolution,
                                        share_resolution_label(resolution),
                                    );
                                }
                            });
                        interface.add_space(6.0);
                        interface.label("Кодировщик");
                        egui::ComboBox::from_id_salt("screen_encoder")
                            .selected_text(self.settings.screen_encoder.label())
                            .show_ui(interface, |interface| {
                                for mode in crate::media::video::encoder_options::EncoderMode::ALL {
                                    interface.selectable_value(&mut self.settings.screen_encoder, mode, mode.label());
                                }
                            });
                        interface.small("Аппаратный кодировщик выбирает Windows. Программный использует CPU; 4K60 зависит от мощности ПК. При ошибке режим и разрешение не меняются автоматически.");
                        if interface.button("Показать графические адаптеры").clicked() {
                            self.graphics_diagnostics = Some(crate::media::video::encoder_options::adapters().map_err(|error| format!("Не удалось прочитать адаптеры: {error:#}")));
                        }
                        if let Some(result) = &self.graphics_diagnostics {
                            match result {
                                Ok(adapters) => {
                                    for adapter in adapters {
                                        interface.small(format!("{} · {} МиБ выделенной памяти{}", adapter.name, adapter.dedicated_mebibytes, if adapter.software { " · программный адаптер" } else { "" }));
                                    }
                                    interface.small("Список адаптеров не подтверждает наличие видеокодера и не определяет, какой из них использует Windows.");
                                }
                                Err(error) => { interface.label(error); }
                            }
                        }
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
                            .text("Видеобитрейт суммарно, Мбит/с"),
                        );
                        interface.checkbox(
                            &mut self.settings.share_audio,
                            "Передавать звук демонстрации",
                        );
                        if self.settings.share_audio {
                            self.draw_share_audio_source(interface);
                        }
                        interface.add_space(12.0);
                        let preview_pending = matches!(
                            self.share_preview,
                            Some(super::share_preview::SharePreview::Loading(_))
                        );
                        interface.horizontal(|interface| {
                            let preview_label = if self.share_preview.is_some() {
                                "Обновить предпросмотр"
                            } else {
                                "Предпросмотр"
                            };
                            if interface
                                .add_enabled(!preview_pending, egui::Button::new(preview_label))
                                .clicked()
                            {
                                self.actions.push(Action::PreviewShare);
                            }
                            if interface
                                .add_enabled(!preview_pending, egui::Button::new(submit))
                                .clicked()
                            {
                                self.actions.push(Action::StartShare);
                            }
                        });
                    }
                });
            if !open {
                self.close_share_dialog();
            }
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
