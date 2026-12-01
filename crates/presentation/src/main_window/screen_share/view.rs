use super::{Dialog, Message, Panel};
use crate::main_window::appearance::{self, Icon, icon_button};
use campfire_application::{
    contacts::RoomParticipant,
    screen_share::{EncoderMode, Outgoing, ScreenAudioSelection, ShareResolution},
};
use iced::{
    Element, Length,
    widget::{
        button, checkbox, column, container, image, pick_list, row, scrollable, slider, text,
    },
};

impl Panel {
    pub(in crate::main_window) fn playback_statistics(
        &self,
        peer: &str,
    ) -> Option<Element<'_, Message>> {
        let incoming = self.incoming.get(peer)?;
        let copy = self.copy;
        let mut values =
            column![text((copy.received)(incoming.frames, incoming.bytes)).size(13)].spacing(3);
        if let Some(source) = incoming.source {
            values = values.push(text((copy.source_rates)(source)).size(13));
        }
        values = values.push(text((copy.viewer_sample)(incoming.diagnostics)).size(13));
        if incoming.decoded.width > 0 {
            values = values.push(text((copy.decoded)(incoming.decoded)).size(13));
        }
        Some(values.into())
    }

    pub(in crate::main_window) fn stream_controls(&self, peer: &str) -> Element<'_, Message> {
        let copy = self.copy;
        let watching = self.is_watching(peer);
        let controls = row![
            button(if watching {
                copy.unmonitor
            } else {
                copy.monitor
            })
            .on_press(Message::Monitor(peer.to_owned(), !watching))
        ]
        .spacing(6);
        let Some(stream) = self.incoming.get(peer) else {
            return controls.into();
        };
        if stream.local || !stream.audio_available {
            return controls.into();
        }
        let volume = self
            .volume_edits
            .get(peer)
            .copied()
            .unwrap_or(stream.volume);
        let target = peer.to_owned();
        controls
            .push(
                button(if stream.muted {
                    copy.unmuted
                } else {
                    copy.muted
                })
                .on_press(Message::Mute(peer.to_owned())),
            )
            .push(
                slider(0..=200, volume, move |value| {
                    Message::EditVolume(target.clone(), value)
                })
                .on_release(Message::SaveVolume(peer.to_owned()))
                .width(Length::Fixed(110.0)),
            )
            .push(text((copy.volume)(volume)).size(13))
            .into()
    }

    pub(in crate::main_window) fn controls(&self, connected: bool) -> Element<'_, Message> {
        let mut controls = row![icon_button(
            Icon::ScreenShare,
            appearance::MUTED,
            self.copy.title,
            connected.then_some(Message::Open),
        )];
        if self.outgoing != Outgoing::Idle {
            controls = controls.push(icon_button(
                Icon::StopSharing,
                appearance::DANGER,
                self.copy.stop,
                (connected && !self.pending_control).then_some(Message::Stop),
            ));
        }
        controls.into()
    }

    pub(in crate::main_window) fn call_controls(&self, connected: bool) -> Element<'_, Message> {
        let copy = self.copy;
        let mut controls =
            row![button(copy.title).on_press_maybe(connected.then_some(Message::OpenInCall))]
                .spacing(6);
        if self.outgoing != Outgoing::Idle {
            controls = controls.push(
                button(copy.stop)
                    .on_press_maybe((connected && !self.pending_control).then_some(Message::Stop)),
            );
        }
        controls.into()
    }

    pub(in crate::main_window) fn dialog<'a>(
        &'a self,
        members: &'a [RoomParticipant],
    ) -> Option<Element<'a, Message>> {
        (self.dialog == Some(Dialog::Main)).then(|| self.dialog_view(members))
    }

    pub(in crate::main_window) fn call_dialog<'a>(
        &'a self,
        members: &'a [RoomParticipant],
    ) -> Option<Element<'a, Message>> {
        (self.dialog == Some(Dialog::Call)).then(|| self.dialog_view(members))
    }

    fn dialog_view<'a>(&'a self, members: &'a [RoomParticipant]) -> Element<'a, Message> {
        let copy = self.copy;
        let idle = self.outgoing == Outgoing::Idle;
        let choosing = self.outgoing != Outgoing::Starting;
        let another_window =
            self.audio_enabled && self.audio_source == ScreenAudioSelection::OtherWindow;
        let application_audio = self.uses_audio_applications();
        let can_start = choosing
            && !self.pending_control
            && !self.listing
            && self.selected.is_some()
            && (!another_window
                || if application_audio {
                    self.audio_application.is_some()
                } else {
                    self.audio_window.is_some()
                });
        let title = if idle { copy.title } else { copy.change_title };
        let mut body = column![];
        if let Outgoing::Live {
            video,
            viewers,
            rates,
            audio,
            capture_audio_drops,
            network_audio_drops,
        } = self.outgoing
        {
            body = body
                .push(text((copy.sent)(video, viewers)))
                .push(text((copy.source_rates)(rates)).size(13));
            if audio {
                body = body.push(
                    text((copy.audio_drops)(capture_audio_drops, network_audio_drops)).size(13),
                );
            }
            for report in &self.viewer_reports {
                body = body
                    .push(text(&report.viewer))
                    .push(text((copy.viewer_sample)(report.sample)).size(13));
            }
        }
        if choosing {
            body = body.push(text(copy.source));
            if !self.sources.is_empty() {
                body = body.push(
                    pick_list(&self.sources[..], self.selected.as_ref(), Message::Select)
                        .width(Length::Fill),
                );
            } else {
                body = body.push(text(if self.listing {
                    copy.listing
                } else {
                    copy.no_sources
                }));
            }
            body = body
                .push(
                    row![
                        button(copy.refresh)
                            .style(appearance::quiet)
                            .on_press_maybe((!self.listing).then_some(Message::Refresh)),
                        button(copy.preview)
                            .style(appearance::quiet)
                            .on_press_maybe(
                                (self.local_preview_available && !self.previewing && !self.listing)
                                    .then_some(Message::LocalPreview)
                            ),
                    ]
                    .spacing(8),
                )
                .push(text(copy.quality));
            body = body.push(selectors(
                ShareResolution::OPTIONS,
                copy.resolutions,
                self.quality.resolution,
                Message::Resolution,
            ));
            body = body.push(
                row![
                    selectors(
                        EncoderMode::ALL,
                        copy.encoders,
                        self.quality.encoder,
                        Message::Encoder
                    ),
                    pick_list(
                        [30, 60],
                        Some(self.quality.frames_per_second),
                        Message::Rate
                    ),
                ]
                .spacing(8),
            );
            body = body.push(
                checkbox(self.quality.bitrate_limit_mbps.is_none())
                    .label(copy.automatic_bitrate)
                    .on_toggle(Message::AutomaticBitrate),
            );
            if let Some(limit) = self.quality.bitrate_limit_mbps {
                body = body.push(text((copy.bitrate_limit)(limit))).push(slider(
                    5..=100,
                    limit,
                    Message::BitrateLimit,
                ));
            }
            let floor = self.quality.minimum_bitrate_mbps;
            body = body.push(text((copy.bitrate_floor)(floor))).push(slider(
                0..=self.quality.bitrate_limit_mbps.unwrap_or(100),
                floor,
                Message::BitrateFloor,
            ));
            body = body.push(
                checkbox(self.audio_enabled)
                    .label(copy.audio)
                    .on_toggle(Message::Audio),
            );
            if self.audio_enabled {
                let mut labels = copy.audio_sources;
                if self.application_audio {
                    labels[2] = copy.audio_application;
                }
                body = body.push(selectors(
                    ScreenAudioSelection::ALL,
                    labels,
                    self.audio_source,
                    Message::AudioSource,
                ));
                if application_audio {
                    body = body.push(button(copy.audio_refresh).on_press_maybe(
                        (!self.scanning_audio).then_some(Message::RefreshApplications),
                    ));
                    if self.scanning_audio {
                        body = body.push(text(copy.listing));
                    } else if self.audio_applications.is_empty() {
                        body = body.push(text(copy.no_audio_applications));
                    } else {
                        body = body.push(
                            pick_list(
                                &self.audio_applications[..],
                                self.audio_application.as_ref(),
                                Message::AudioApplication,
                            )
                            .width(Length::Fill),
                        );
                    }
                } else if another_window {
                    body = body.push(
                        pick_list(
                            &self.windows[..],
                            self.audio_window.as_ref(),
                            Message::AudioWindow,
                        )
                        .width(Length::Fill),
                    );
                }
            }
        }
        if self.outgoing == Outgoing::Starting || self.pending_control && idle {
            body = body.push(text(copy.starting));
        }
        if self.previewing {
            body = body.push(text(copy.previewing));
        }
        if let Some(preview) = &self.preview {
            body = body.push(
                image(preview.clone())
                    .width(Length::Fill)
                    .height(Length::Fixed(250.0)),
            );
        }
        let sharing = members.iter().filter(|member| member.sharing);
        if sharing.clone().next().is_some() {
            body = body.push(text(copy.remote).size(18));
        }
        for member in sharing {
            let stats = self.incoming.get(&member.id);
            let monitoring = stats.is_some();
            let mut controls = row![
                text(&member.name).width(Length::Fill),
                button(if monitoring {
                    copy.unmonitor
                } else {
                    copy.monitor
                })
                .on_press(Message::Monitor(member.id.clone(), !monitoring)),
            ]
            .spacing(6);
            if let Some(stats) = stats {
                controls = controls.push(
                    button(copy.preview)
                        .style(appearance::quiet)
                        .on_press_maybe(
                            (!self.previewing).then(|| Message::RemotePreview(member.id.clone())),
                        ),
                );
                body = body.push(controls);
                if let Some(statistics) = self.playback_statistics(&stats.peer) {
                    body = body.push(statistics);
                }
            } else {
                body = body.push(controls);
            }
        }
        if let Some(error) = self.error {
            body = body.push(text((copy.error)(error)));
        }
        let mut footer = row![].spacing(8);
        if choosing {
            footer = footer.push(
                button(if idle { copy.start } else { copy.change_source })
                    .style(appearance::accent)
                    .on_press_maybe(can_start.then_some(Message::Start)),
            );
        }
        if !idle {
            footer = footer.push(
                button(copy.stop)
                    .style(appearance::danger)
                    .on_press_maybe((!self.pending_control).then_some(Message::Stop)),
            );
        }
        let footer = footer.push(
            button(copy.close)
                .style(appearance::quiet)
                .on_press(Message::Close),
        );
        container(column![
            container(text(title).size(22))
                .padding([14, 22])
                .width(Length::Fill)
                .style(appearance::surface),
            scrollable(body.spacing(10).padding([16, 22])).height(Length::Fill),
            container(footer.wrap())
                .padding([12, 22])
                .width(Length::Fill)
                .style(appearance::surface),
        ])
        .height(Length::Fill)
        .max_width(690)
        .max_height(700)
        .clip(true)
        .style(appearance::dialog)
        .into()
    }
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
    controls.into()
}
