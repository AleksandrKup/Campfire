use super::{Choice, Message, Panel};
use crate::localization::tr;
use crate::main_window::appearance::{self, Icon};
use campfire_application::{
    capture_catalog::{ScreenSource, SourceLabel},
    contacts::RoomParticipant,
    screen_share::{EncoderMode, Outgoing, ScreenAudioSelection, ShareResolution},
};
use iced::{
    Alignment, Element, Font, Length, Size, font,
    widget::{
        Column, button, checkbox, column, container, image, pick_list, radio, responsive, row,
        rule, scrollable, slider, space, text, tooltip,
    },
};

impl Panel {
    pub(in crate::main_window) fn source_statistics(
        &self,
        rates: campfire_application::media_statistics::SourceRates,
    ) -> Element<'_, Message> {
        text((self.copy.source_rates)(rates)).size(13).into()
    }

    pub(in crate::main_window) fn outgoing_statistics(&self) -> Option<Column<'_, Message>> {
        let Outgoing::Live {
            video,
            viewers,
            rates,
            audio,
            capture_audio_drops,
            network_audio_drops,
        } = self.outgoing
        else {
            return self.is_sharing().then(|| column![text(self.copy.starting)]);
        };
        let copy = self.copy;
        let mut details = column![
            text((copy.sent)(video, viewers)),
            self.source_statistics(rates),
        ]
        .spacing(6);
        if audio {
            details = details
                .push(text((copy.audio_drops)(capture_audio_drops, network_audio_drops)).size(13));
        }
        for report in &self.viewer_reports {
            details = details
                .push(text(&report.viewer))
                .push(text((copy.viewer_sample)(report.sample)).size(13));
        }
        Some(details)
    }

    pub(in crate::main_window) fn playback_statistics(
        &self,
        peer: &str,
    ) -> Option<Element<'_, Message>> {
        let incoming = self.incoming.get(peer)?;
        let copy = self.copy;
        let mut values = column![].spacing(3);
        if let Some(source) = incoming.source {
            values = values.push(text((copy.source_rates)(source)).size(13));
        }
        values = values.push(text((copy.viewer_sample)(incoming.diagnostics)).size(13));
        if incoming.decoded.width > 0 {
            values = values.push(text((copy.decoded)(incoming.decoded)).size(13));
        }
        Some(values.into())
    }

    pub(in crate::main_window) fn stream_audio_controls(
        &self,
        peer: &str,
    ) -> Option<Element<'_, Message>> {
        self.stream_audio_controls_view(peer, false)
    }

    pub(in crate::main_window) fn stream_audio_menu_controls(
        &self,
        peer: &str,
    ) -> Option<Element<'_, Message>> {
        self.stream_audio_controls_view(peer, true)
    }

    fn stream_audio_controls_view(
        &self,
        peer: &str,
        expanded: bool,
    ) -> Option<Element<'_, Message>> {
        let stream = self.incoming.get(peer)?;
        if stream.local || !stream.audio_available {
            return None;
        }
        let copy = self.copy;
        let volume = self
            .volume_edits
            .get(peer)
            .copied()
            .unwrap_or(stream.volume);
        let target = peer.to_owned();
        Some(
            row![
                appearance::sized_call_icon(
                    if stream.muted {
                        Icon::SpeakerMuted
                    } else {
                        Icon::Speaker
                    },
                    stream.muted,
                    if stream.muted {
                        copy.unmuted
                    } else {
                        copy.muted
                    },
                    Some(Message::Mute(peer.to_owned())),
                    if expanded { 28.0 } else { 34.0 },
                ),
                iced::widget::tooltip(
                    slider(0..=200, volume, move |value| {
                        Message::EditVolume(target.clone(), value)
                    })
                    .style(appearance::fields::slider)
                    .on_release(Message::SaveVolume(peer.to_owned()))
                    .width(if expanded {
                        Length::Fill
                    } else {
                        Length::Fixed(56.0)
                    }),
                    text((copy.volume)(volume)).size(13),
                    iced::widget::tooltip::Position::Top,
                ),
                expanded.then(|| text(format!("{volume}%")).size(11).width(43)),
            ]
            .align_y(Alignment::Center)
            .spacing(4)
            .into(),
        )
    }

    pub(in crate::main_window) fn is_sharing(&self) -> bool {
        self.outgoing != Outgoing::Idle || self.pending_control
    }

    pub(in crate::main_window) fn call_controls(
        &self,
        members: &[RoomParticipant],
        connected: bool,
        button_size: f32,
    ) -> Element<'_, Message> {
        let copy = self.copy;
        let sharing = self.is_sharing();
        let icon = |kind, active, hint, action| {
            appearance::sized_call_icon(kind, active, hint, action, button_size)
        };
        let mut controls = row![icon(
            if sharing {
                Icon::StopSharing
            } else {
                Icon::ScreenShare
            },
            sharing,
            if sharing { copy.stop } else { copy.title },
            (connected && (!self.pending_control || self.outgoing == Outgoing::Starting))
                .then_some(if sharing {
                    Message::Stop
                } else {
                    Message::Open
                }),
        ),]
        .align_y(Alignment::Center)
        .spacing(3);
        if matches!(self.outgoing, Outgoing::Live { .. }) {
            let change = (connected && !self.pending_control).then_some(Message::Open);
            controls = controls.push(icon(Icon::ScreenShare, false, copy.change_source, change));
            if let Some(local) = members.iter().find(|member| member.local) {
                let watching = self.is_watching(&local.id);
                controls = controls.push(icon(
                    Icon::Eye,
                    watching,
                    if watching {
                        tr!(hide_my_stream_locally)
                    } else {
                        tr!(show_my_stream_locally)
                    },
                    connected.then(|| Message::Monitor(local.id.clone(), !watching)),
                ));
            }
        }
        controls.into()
    }

    pub(in crate::main_window) fn dialog<'a>(
        &'a self,
        members: &'a [RoomParticipant],
    ) -> Option<Element<'a, Message>> {
        self.dialog_open().then(|| {
            // The modal wrapper centers this card and masks native video with
            // its bounds. A fill-sized responsive root would hide every tile.
            responsive(move |available| self.dialog_view(members, available))
                .width(Length::Shrink)
                .height(Length::Shrink)
                .into()
        })
    }

    fn dialog_view<'a>(
        &'a self,
        members: &'a [RoomParticipant],
        available: Size,
    ) -> Element<'a, Message> {
        let copy = self.copy;
        let replacing = matches!(self.outgoing, Outgoing::Live { .. });
        let title = if replacing {
            copy.change_title
        } else {
            copy.title
        };
        let width = (available.width - 16.0)
            .clamp(320.0, 620.0)
            .min(available.width);
        let body_height = (available.height - 158.0).clamp(120.0, 540.0);
        let mut body = column![section(self.source_options(available.height).into())];
        if self.selected.is_some() {
            body = body
                .push(section(self.quality_options(width)))
                .push(section(self.audio_options()));
        }
        if let Some(outgoing) = self.outgoing_statistics() {
            body = body.push(section(outgoing.into()));
        }
        if let Some(details) = self.remote_stream_details(members) {
            body = body.push(details);
        }
        if let Some(error) = self.error {
            body = body.push(text((copy.error)(error)).color(appearance::DANGER));
        }

        let another_audio_source =
            self.audio_enabled && self.audio_source == ScreenAudioSelection::OtherWindow;
        let can_start = self.selected.is_some()
            && !self.listing
            && !self.previewing
            && !self.pending_control
            && self.outgoing != Outgoing::Starting
            && (!another_audio_source
                || if self.application_audio {
                    self.audio_application.is_some()
                } else {
                    self.audio_window.is_some()
                });
        let footer = row![
            space::horizontal(),
            button(if replacing {
                copy.change_source
            } else {
                copy.start
            })
            .padding([8, 12])
            .style(appearance::accent)
            .on_press_maybe(can_start.then_some(Message::Start)),
        ];

        container(column![
            container(
                row![
                    text(title)
                        .size(20)
                        .font(Font {
                            weight: font::Weight::Semibold,
                            ..Font::DEFAULT
                        })
                        .width(Length::Fill),
                    appearance::icon_button(
                        Icon::Close,
                        appearance::MUTED,
                        tr!(close),
                        Some(Message::Close),
                    ),
                ]
                .align_y(Alignment::Center)
                .spacing(8)
            )
            .padding([12, 18])
            .width(Length::Fill),
            rule::horizontal(1).style(appearance::rule_style),
            container(
                container(
                    scrollable(body.spacing(14))
                        .spacing(8)
                        .style(appearance::fields::scrollable)
                        .height(Length::Shrink)
                        .width(Length::Fill)
                )
                .max_height(body_height)
            )
            .padding([12, 18])
            .width(Length::Fill),
            rule::horizontal(1).style(appearance::rule_style),
            container(footer)
                .padding([12, 18])
                .align_right(Length::Fill)
        ])
        .width(width)
        .style(appearance::dialog)
        .into()
    }

    fn source_options(&self, window_height: f32) -> Column<'_, Message> {
        let mut body = column![
            row![
                field_label(tr!(what_do_you_want_to_share)).width(Length::Fill),
                button(text(self.copy.refresh).size(13))
                    .style(appearance::link)
                    .on_press_maybe(
                        (!self.listing && !self.pending_control).then_some(Message::Refresh)
                    ),
            ]
            .align_y(Alignment::Center)
            .spacing(8),
        ]
        .spacing(8);
        if self.listing {
            body = body.push(text(tr!(finding_screens_and_windows)));
        } else if self.sources.is_empty() {
            body = body.push(text(tr!(no_screens_or_windows_available)));
        } else if matches!(
            self.sources.as_slice(),
            [Choice {
                value: ScreenSource::Display(None),
                ..
            }]
        ) {
            body = body.push(text(tr!(iced_share_portal_source)).color(appearance::MUTED));
        } else {
            body = body.push(
                pick_list(&self.sources[..], self.selected.as_ref(), Message::Select)
                    .style(appearance::fields::pick_list)
                    .menu_style(appearance::fields::pick_menu)
                    .width(Length::Fill),
            );
        }
        if self.local_preview_available {
            body = body.push(
                button(
                    text(if self.preview.is_some() {
                        tr!(refresh_preview)
                    } else {
                        self.copy.preview
                    })
                    .size(13),
                )
                .style(appearance::link)
                .on_press_maybe(
                    (!self.listing
                        && !self.previewing
                        && !self.pending_control
                        && self.outgoing != Outgoing::Starting)
                        .then_some(Message::LocalPreview),
                ),
            );
        }
        if self.previewing {
            body = body.push(text(self.copy.previewing));
        }
        if let Some(preview) = &self.preview {
            let height = (window_height * 0.4).clamp(120.0, 260.0);
            body = body
                .push(text(tr!(preview_visible_only_on_this_pc)).size(13))
                .push(
                    container(container(image(preview.clone())).max_height(height))
                        .center_x(Length::Fill),
                );
        }
        body
    }

    fn quality_options(&self, dialog_width: f32) -> Element<'_, Message> {
        let copy = self.copy;
        let resolutions = ShareResolution::OPTIONS.map(|value| Choice {
            name: match value.maximum_size() {
                Some(size) => tr!(up_to, size.width, size.height),
                None => tr!(original_up_to_4k).into(),
            },
            value,
        });
        let resolution = resolutions
            .iter()
            .find(|choice| choice.value == self.quality.resolution)
            .cloned();
        let hardware_name = copy.encoders[0].to_owned();
        let encoders = [
            Choice {
                name: hardware_name,
                value: EncoderMode::Hardware,
            },
            Choice {
                name: copy.encoders[1].to_owned(),
                value: EncoderMode::Software,
            },
        ];
        let mut encoders = encoders.to_vec();
        encoders.insert(
            1,
            Choice {
                name: copy.encoders[2].to_owned(),
                value: EncoderMode::HardwareHevc,
            },
        );
        encoders.insert(
            0,
            Choice {
                name: copy.encoders[3].to_owned(),
                value: EncoderMode::Automatic,
            },
        );
        let encoder = encoders
            .iter()
            .find(|choice| choice.value == self.quality.encoder)
            .cloned();
        let resolution_field = column![
            field_label(tr!(stream_resolution)),
            pick_list(
                resolutions,
                resolution,
                |choice: Choice<ShareResolution>| Message::Resolution(choice.value)
            )
            .style(appearance::fields::pick_list)
            .menu_style(appearance::fields::pick_menu)
            .width(Length::Fill),
        ]
        .spacing(6)
        .width(Length::Fill);
        #[cfg(windows)]
        let encoder_help = tr!(windows_selects_the_hardware_encoder_software_encoding_uses_the);
        #[cfg(target_os = "linux")]
        let encoder_help = tr!(iced_share_encoder_limits);
        let encoder_field = column![
            tooltip(
                field_label(tr!(encoder)),
                text(encoder_help).size(13).width(300),
                tooltip::Position::Top
            )
            .style(|theme| appearance::card(theme, 8.0)),
            pick_list(encoders, encoder, |choice: Choice<EncoderMode>| {
                Message::Encoder(choice.value)
            })
            .style(appearance::fields::pick_list)
            .menu_style(appearance::fields::pick_menu)
            .width(Length::Fill),
        ]
        .spacing(6)
        .width(Length::Fill);
        let format_fields: Element<'_, Message> = if dialog_width >= 600.0 {
            row![resolution_field, encoder_field].spacing(12).into()
        } else {
            column![resolution_field, encoder_field].spacing(10).into()
        };
        let mut body = column![format_fields].spacing(10);

        body = body
            .push(field_label(tr!(frame_rate)))
            .push(selectors(
                [30, 60],
                [tr!(message_30_fps), tr!(message_60_fps)],
                self.quality.frames_per_second,
                Message::Rate,
            ))
            .push(
                checkbox(self.quality.bitrate_limit_mbps.is_none())
                    .style(appearance::fields::checkbox)
                    .label(copy.automatic_bitrate)
                    .on_toggle(Message::AutomaticBitrate),
            );

        let floor = self.quality.minimum_bitrate_mbps;
        if let Some(limit) = self.quality.bitrate_limit_mbps {
            body = body.push(
                column![
                    text((copy.bitrate_limit)(limit)).size(13),
                    slider(floor.max(5)..=100, limit, Message::BitrateLimit)
                        .style(appearance::fields::slider),
                ]
                .spacing(5),
            );
        }
        body.push(
            column![
                text((copy.bitrate_floor)(floor)).size(13),
                slider(
                    0..=self.quality.bitrate_limit_mbps.unwrap_or(100),
                    floor,
                    Message::BitrateFloor
                )
                .style(appearance::fields::slider),
            ]
            .spacing(5),
        )
        .push(
            text(tr!(these_limits_apply_to_the_combined_target_video_bitrate))
                .size(13)
                .color(appearance::MUTED),
        )
        .push(rule::horizontal(1).style(appearance::rule_style))
        .push(self.graphics_adapter_details())
        .into()
    }

    fn graphics_adapter_details(&self) -> Column<'_, Message> {
        let mut details = column![
            button(text(tr!(show_graphics_adapters)).size(13))
                .style(appearance::link)
                .on_press_maybe((!self.scanning_graphics).then_some(Message::ScanGraphicsAdapters)),
        ]
        .spacing(6);
        if self.scanning_graphics {
            details =
                details.push(text(tr!(iced_share_graphics_scanning)).color(appearance::MUTED));
        }
        if let Some(adapters) = &self.graphics_adapters {
            match adapters {
                Ok(adapters) if adapters.is_empty() => {
                    details =
                        details.push(text(tr!(iced_share_graphics_empty)).color(appearance::MUTED));
                }
                Ok(adapters) => {
                    for adapter in adapters {
                        details = details.push(
                            text(tr!(
                                mib_dedicated_memory,
                                adapter.name,
                                adapter.dedicated_mebibytes,
                                if adapter.software {
                                    tr!(software_adapter)
                                } else {
                                    ""
                                }
                            ))
                            .size(13),
                        );
                    }
                    #[cfg(windows)]
                    {
                        details = details.push(
                            text(tr!(
                                windows_selects_the_video_encoder_independently_of_this_adapter
                            ))
                            .size(13)
                            .color(appearance::MUTED),
                        );
                    }
                }
                Err(error) => {
                    details =
                        details.push(text((self.copy.error)(*error)).color(appearance::DANGER));
                }
            }
        }
        details
    }

    fn audio_options(&self) -> Element<'_, Message> {
        let copy = self.copy;
        let mut body = column![
            checkbox(self.audio_enabled)
                .style(appearance::fields::checkbox)
                .label(tr!(share_stream_audio))
                .on_toggle(Message::Audio),
        ]
        .spacing(8);
        if !self.audio_enabled {
            return body.into();
        }
        for (value, label) in ScreenAudioSelection::ALL
            .into_iter()
            .zip(copy.audio_sources)
        {
            let label = if self.application_audio {
                match value {
                    ScreenAudioSelection::FollowVideo => tr!(screen_audio_all_apps_except_campfire),
                    ScreenAudioSelection::OtherWindow => copy.audio_application,
                    ScreenAudioSelection::AllApplications => label,
                }
            } else {
                label
            };
            body = body.push(
                radio(label, value, Some(self.audio_source), Message::AudioSource)
                    .style(appearance::fields::radio),
            );
        }
        if self.audio_source == ScreenAudioSelection::OtherWindow {
            if self.application_audio {
                body = body.push(
                    button(copy.audio_refresh)
                        .style(appearance::quiet)
                        .on_press_maybe(
                            (!self.scanning_audio).then_some(Message::RefreshApplications),
                        ),
                );
                if self.scanning_audio {
                    body = body.push(text(copy.listing));
                } else if self.audio_applications.is_empty() {
                    body = body.push(text(copy.no_audio_applications));
                } else {
                    body = body.push(options_list(
                        &self.audio_applications,
                        self.audio_application.as_ref(),
                        Message::AudioApplication,
                    ));
                }
                body = body.push(
                    text(tr!(audio_is_shared_only_from_the_selected_app_and))
                        .size(13)
                        .color(appearance::MUTED),
                );
            } else {
                body = body.push(text(tr!(choose_an_application_window)));
                body = body.push(options_list(
                    &self.windows,
                    self.audio_window.as_ref(),
                    Message::AudioWindow,
                ));
            }
        }
        #[cfg(windows)]
        let audio_help = match self.audio_source {
            ScreenAudioSelection::FollowVideo => {
                tr!(screen_sharing_captures_audio_from_all_apps_except_campfire)
            }
            ScreenAudioSelection::AllApplications => {
                tr!(share_audio_from_apps_including_their_notifications_campfire_audio)
            }
            ScreenAudioSelection::OtherWindow => {
                tr!(share_audio_from_the_selected_app_and_its_child)
            }
        };
        #[cfg(target_os = "linux")]
        let audio_help = tr!(audio_capture_uses_pulseaudio_or_pipewire_pulse);
        body.push(text(audio_help).size(13).color(appearance::MUTED))
            .into()
    }

    fn remote_stream_details<'a>(
        &'a self,
        members: &'a [RoomParticipant],
    ) -> Option<Element<'a, Message>> {
        let mut sharing = members
            .iter()
            .filter(|member| member.sharing && !member.local)
            .peekable();
        sharing.peek()?;
        let copy = self.copy;
        let mut details = column![
            button(
                row![
                    text(if self.remote_streams_expanded {
                        "▾"
                    } else {
                        "▸"
                    })
                    .size(14),
                    text(copy.remote).size(14),
                ]
                .spacing(8)
                .align_y(Alignment::Center)
            )
            .style(appearance::link)
            .width(Length::Fill)
            .on_press(Message::ToggleRemoteStreams),
        ]
        .spacing(10);
        if !self.remote_streams_expanded {
            return Some(section(details.into()));
        }
        for member in sharing {
            let monitoring = self.is_watching(&member.id);
            details = details.push(text(&member.name).wrapping(text::Wrapping::WordOrGlyph));
            let mut controls = row![
                button(if monitoring {
                    copy.unmonitor
                } else {
                    copy.monitor
                })
                .style(appearance::quiet)
                .on_press(Message::Monitor(member.id.clone(), !monitoring)),
            ]
            .spacing(6);
            if monitoring {
                controls = controls.push(
                    button(copy.preview)
                        .style(appearance::quiet)
                        .on_press_maybe(
                            (!self.previewing).then(|| Message::RemotePreview(member.id.clone())),
                        ),
                );
            }
            details = details.push(controls.wrap());
            if let Some(statistics) = self.playback_statistics(&member.id) {
                details = details.push(statistics);
            }
        }
        Some(section(details.into()))
    }
}

fn field_label(label: &'static str) -> iced::widget::Text<'static> {
    text(label).size(14).font(Font {
        weight: font::Weight::Semibold,
        ..Font::DEFAULT
    })
}

fn section(content: Element<'_, Message>) -> Element<'_, Message> {
    container(content)
        .padding(12)
        .width(Length::Fill)
        .style(|theme| appearance::card(theme, 10.0))
        .into()
}

fn options_list<'a, Value: Clone + PartialEq + 'a>(
    options: &'a [Choice<Value, SourceLabel>],
    selected: Option<&Choice<Value, SourceLabel>>,
    on_selected: impl Fn(Choice<Value, SourceLabel>) -> Message,
) -> Element<'a, Message> {
    let mut rows = column![].spacing(2);
    for choice in options {
        let selected = selected == Some(choice);
        rows = rows.push(
            button(text(choice.to_string()).wrapping(text::Wrapping::WordOrGlyph))
                .width(Length::Fill)
                .style(if selected {
                    appearance::selected_tab
                } else {
                    appearance::quiet
                })
                .on_press_maybe((!selected).then(|| on_selected(choice.clone()))),
        );
    }
    container(
        scrollable(rows)
            .style(appearance::fields::scrollable)
            .height(Length::Shrink),
    )
    .max_height(90)
    .into()
}

fn selectors<'a, Value: Copy + PartialEq>(
    choices: impl IntoIterator<Item = Value>,
    labels: impl IntoIterator<Item = &'a str>,
    selected: Value,
    build: impl Fn(Value) -> Message,
) -> Element<'a, Message> {
    let mut controls = row![].spacing(5);
    for (value, title) in choices.into_iter().zip(labels) {
        controls = controls.push(
            button(title)
                .style(if selected == value {
                    appearance::selected_tab
                } else {
                    appearance::quiet
                })
                .on_press_maybe((selected != value).then(|| build(value))),
        );
    }
    controls.wrap().into()
}
