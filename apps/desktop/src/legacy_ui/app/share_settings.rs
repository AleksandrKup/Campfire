use super::{Action, Campfire};
use crate::localization::tr;
use crate::media::video::encoder_options::encoder_label;
use crate::ui::{controls, theme};
use campfire_application::screen_share::EncoderMode;
use campfire_application::screen_share::ShareResolution;
use eframe::egui::{self, Color32, RichText};

fn share_resolution_label(resolution: ShareResolution) -> String {
    match resolution.maximum_size() {
        Some(size) => tr!(up_to, size.width, size.height),
        None => tr!(original_up_to_4k).into(),
    }
}

impl Campfire {
    pub(super) fn draw_share_settings(&mut self, context: &egui::Context) {
        let width = (context.content_rect().width() - 48.0).clamp(360.0, 620.0);
        let body_height = (context.content_rect().height() - 190.0).clamp(180.0, 540.0);
        let replacing = self.sharing.is_some();
        let title = if replacing {
            tr!(change_stream_source)
        } else {
            tr!(share_screen)
        };
        let submit = if replacing {
            tr!(change_source)
        } else {
            tr!(start_streaming)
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
                                tr!(refresh_preview)
                            } else {
                                tr!(preview)
                            };
                            let preview_available =
                                self.sources.get(self.selected_source).is_some_and(
                                    |(_, source)| self.capture_sources.supports_preview(source),
                                );
                            if preview_available
                                && interface
                                    .add_enabled(ready, egui::Button::new(preview_label))
                                    .clicked()
                            {
                                self.actions.push(Action::PreviewShare);
                            }
                            close = interface.button(tr!(cancel)).clicked();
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
        interface.label(tr!(what_do_you_want_to_share));
        if self.sources.is_empty() {
            interface.label(if self.capture_sources.is_loading() {
                tr!(finding_screens_and_windows)
            } else {
                tr!(no_screens_or_windows_available)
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
            interface.label(tr!(stream_resolution));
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
            interface.label(tr!(encoder));
            egui::ComboBox::from_id_salt("screen_encoder")
                .selected_text(encoder_label(self.settings.screen_encoder))
                .show_ui(interface, |interface| {
                    for mode in EncoderMode::ALL {
                        interface.selectable_value(
                            &mut self.settings.screen_encoder,
                            mode,
                            encoder_label(mode),
                        );
                    }
                });
            interface.small(tr!(
                windows_selects_the_hardware_encoder_software_encoding_uses_the
            ));
            if interface
                .add_enabled(
                    self.graphics_adapter_scan.is_none(),
                    egui::Button::new(tr!(show_graphics_adapters)),
                )
                .clicked()
            {
                self.actions.push(Action::InspectGraphicsAdapters);
            }
            if let Some(result) = &self.graphics_diagnostics {
                match result {
                    Ok(adapters) => {
                        for adapter in adapters {
                            interface.small(tr!(
                                mib_dedicated_memory,
                                adapter.name,
                                adapter.dedicated_mebibytes,
                                if adapter.software {
                                    tr!(software_adapter)
                                } else {
                                    ""
                                }
                            ));
                        }
                        interface.small(tr!(
                            windows_selects_the_video_encoder_independently_of_this_adapter
                        ));
                    }
                    Err(error) => {
                        interface.label(error);
                    }
                }
            }
            interface.label(tr!(frame_rate));
            interface.horizontal(|interface| {
                interface.selectable_value(
                    &mut self.settings.screen_frames_per_second,
                    30,
                    tr!(message_30_fps),
                );
                interface.selectable_value(
                    &mut self.settings.screen_frames_per_second,
                    60,
                    tr!(message_60_fps),
                );
            });
            let mut automatic = self.settings.screen_bitrate_limit().is_none();
            if interface
                .checkbox(&mut automatic, tr!(adjust_video_bitrate_automatically))
                .changed()
            {
                self.settings.screen_automatic_bitrate = Some(automatic);
                self.settings.normalize_screen_bitrate();
            }
            if !automatic {
                let ceiling_range = self.settings.screen_ceiling_range();
                interface.add(
                    egui::Slider::new(&mut self.settings.screen_megabits_per_second, ceiling_range)
                        .text(tr!(maximum_mbps)),
                );
            }
            let floor_range = self.settings.screen_floor_range();
            interface.add(
                egui::Slider::new(&mut self.settings.screen_minimum_mbps, floor_range)
                    .text(tr!(minimum_mbps)),
            );
            interface.small(tr!(these_limits_apply_to_the_combined_target_video_bitrate));
            interface.checkbox(&mut self.settings.share_audio, tr!(share_stream_audio));
            if self.settings.share_audio {
                self.draw_share_audio_source(interface);
            }
        }
    }
}
