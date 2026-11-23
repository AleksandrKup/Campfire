use super::{Action, Campfire};
use crate::media::screen::ShareResolution;
use crate::ui::{controls, theme};
use eframe::egui::{self, Color32, RichText};

fn share_resolution_label(resolution: ShareResolution) -> String {
    match resolution.maximum_size() {
        Some(size) => format!("До {}×{}", size.width, size.height),
        None => "Исходное (до 4K)".into(),
    }
}

impl Campfire {
    pub(super) fn draw_share_settings(&mut self, context: &egui::Context) {
        let width = (context.content_rect().width() - 48.0).clamp(360.0, 620.0);
        let body_height = (context.content_rect().height() - 190.0).clamp(180.0, 540.0);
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
        let modal = crate::ui::dialog::modal(egui::Id::new("screen_share_source"))
            .backdrop_color(Color32::from_black_alpha(156))
            .frame(crate::ui::dialog::frame(0))
            .show(context, |interface| {
                interface.set_width(width);
                interface.spacing_mut().item_spacing.y = 0.0;
                egui::Frame::new()
                    .fill(theme::surface_color())
                    .corner_radius(egui::CornerRadius {
                        nw: 16,
                        ne: 16,
                        sw: 0,
                        se: 0,
                    })
                    .inner_margin(egui::Margin::symmetric(22, 14))
                    .show(interface, |interface| {
                        interface.set_width(width - 44.0);
                        interface.label(RichText::new(title).strong().size(22.0));
                    });
                egui::Frame::new()
                    .inner_margin(egui::Margin::symmetric(22, 16))
                    .show(interface, |interface| {
                        interface.set_width(width - 44.0);
                        interface.spacing_mut().item_spacing.y = 10.0;
                        egui::ScrollArea::vertical()
                            .id_salt("share_settings_body")
                            .max_height(body_height)
                            .min_scrolled_height(0.0)
                            .show(interface, |interface| {
                                self.draw_share_options(interface);
                            });
                    });
                egui::Frame::new()
                    .fill(theme::surface_color())
                    .corner_radius(egui::CornerRadius {
                        nw: 0,
                        ne: 0,
                        sw: 16,
                        se: 16,
                    })
                    .inner_margin(egui::Margin::symmetric(22, 12))
                    .show(interface, |interface| {
                        interface.set_width(width - 44.0);
                        interface.spacing_mut().item_spacing.y = 8.0;
                        let preview_pending = matches!(
                            self.share_preview,
                            Some(super::share_preview::SharePreview::Loading(_))
                        );
                        let ready = !self.sources.is_empty() && !preview_pending;
                        let mut close = false;
                        interface.horizontal_wrapped(|interface| {
                            if interface
                                .add_enabled(ready, controls::primary_button(submit))
                                .clicked()
                            {
                                self.actions.push(Action::StartShare);
                            }
                            let preview_label = if self.share_preview.is_some() {
                                "Обновить предпросмотр"
                            } else {
                                "Предпросмотр"
                            };
                            let preview_available =
                                self.selected_share_source().is_ok_and(|source| {
                                    crate::media::screen::supports_preview(&source)
                                });
                            if preview_available
                                && interface
                                    .add_enabled(ready, egui::Button::new(preview_label))
                                    .clicked()
                            {
                                self.actions.push(Action::PreviewShare);
                            }
                            close = interface.button("Отмена").clicked();
                        });
                        close
                    })
                    .inner
            });
        if modal.inner || modal.should_close() {
            self.close_share_dialog();
        }
    }
    fn draw_share_options(&mut self, interface: &mut egui::Ui) {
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
                .width(interface.available_width().min(430.0))
                .wrap_mode(egui::TextWrapMode::Truncate)
                .selected_text(&self.sources[self.selected_source].0)
                .show_ui(interface, |interface| {
                    for (source_index, (name, _)) in self.sources.iter().enumerate() {
                        interface.selectable_value(&mut self.selected_source, source_index, name);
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
                        interface.selectable_value(
                            &mut self.settings.screen_encoder,
                            mode,
                            mode.label(),
                        );
                    }
                });
            interface.small("Аппаратный кодировщик выбирает Windows. Программный использует CPU; 4K60 зависит от мощности ПК. При ошибке режим и разрешение не меняются автоматически.");
            if interface.button("Показать графические адаптеры").clicked()
            {
                self.graphics_diagnostics = Some(
                    crate::media::video::encoder_options::adapters()
                        .map_err(|error| format!("Не удалось прочитать адаптеры: {error:#}")),
                );
            }
            if let Some(result) = &self.graphics_diagnostics {
                match result {
                    Ok(adapters) => {
                        for adapter in adapters {
                            interface.small(format!(
                                "{} · {} МиБ выделенной памяти{}",
                                adapter.name,
                                adapter.dedicated_mebibytes,
                                if adapter.software {
                                    " · программный адаптер"
                                } else {
                                    ""
                                }
                            ));
                        }
                        interface.small("Список адаптеров не подтверждает наличие видеокодера и не определяет, какой из них использует Windows.");
                    }
                    Err(error) => {
                        interface.label(error);
                    }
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
            let mut automatic = self.settings.screen_bitrate_limit().is_none();
            if interface
                .checkbox(&mut automatic, "Подбирать видеобитрейт автоматически")
                .changed()
            {
                self.settings.screen_automatic_bitrate = Some(automatic);
            }
            interface.add(
                egui::Slider::new(&mut self.settings.screen_minimum_mbps, 0..=100)
                    .text("Нижний предел, Мбит/с"),
            );
            if !automatic {
                let minimum = self.settings.screen_minimum_mbps.max(5);
                self.settings.screen_megabits_per_second =
                    self.settings.screen_megabits_per_second.max(minimum);
                interface.add(
                    egui::Slider::new(&mut self.settings.screen_megabits_per_second, minimum..=100)
                        .text("Верхний предел, Мбит/с"),
                );
            }
            interface.small("Пределы задают суммарный целевой битрейт видео и делятся между зрителями. Нижний предел 0 отключает минимум. На неподвижном изображении фактический трафик может быть ниже.");
            interface.checkbox(
                &mut self.settings.share_audio,
                "Передавать звук демонстрации",
            );
            if self.settings.share_audio {
                self.draw_share_audio_source(interface);
            }
        }
    }
}
