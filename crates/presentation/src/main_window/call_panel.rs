use super::{MainWindow, Message, appearance, pane_resize};
use campfire_application::{
    calls::{CallPhase, EndReason, Error, MissedCall, MissedReason, Request, Snapshot, Source},
    room::{
        RoomWorkspace, VoiceChannel, VoiceRequest,
        layout::{self, TileKey},
    },
};
use iced::{
    Alignment, Element, Font, Length, Padding, font,
    widget::{
        Column, button, checkbox, column, container, mouse_area, responsive, row, scrollable,
        space, text,
    },
};

pub(super) mod selection;
pub(super) mod stage;

#[derive(Clone, Copy)]
pub struct CallCopy {
    pub participant_voice: super::ParticipantVoiceCopy,
    pub title: &'static str,
    pub incoming: &'static str,
    pub private_call: &'static str,
    pub accept: &'static str,
    pub decline: &'static str,
    pub preparing: &'static str,
    pub fullscreen: &'static str,
    pub exit_fullscreen: &'static str,
    pub no_streams: &'static str,
    pub streams_only: &'static str,
    pub tile_options: &'static str,
    pub pinned: &'static str,
    pub pin_tile: &'static str,
    pub unpin_tile: &'static str,
    pub move_earlier: &'static str,
    pub move_later: &'static str,
    pub reset_tiles: &'static str,
    pub enlarge_stream: &'static str,
    pub show_all: &'static str,
    pub stream: &'static str,
    pub stream_connecting: &'static str,
    pub open_stream_window: &'static str,
    pub show_stream_window: &'static str,
    pub in_stream_window: &'static str,
    pub layout_error: fn(layout::Error) -> &'static str,
    pub cancel_invite: &'static str,
    pub hide: &'static str,
    pub switch_voice: &'static str,
    pub invitation_details: fn(&str, &str) -> String,
    pub choose: &'static str,
    pub selection_hint: &'static str,
    pub select_all: &'static str,
    pub clear: &'static str,
    pub in_room: &'static str,
    pub online_friend: &'static str,
    pub join_voice: &'static str,
    pub ring_selected: fn(usize) -> String,
    pub missed: &'static str,
    pub no_missed: &'static str,
    pub missed_contact: &'static str,
    pub missed_room: &'static str,
    pub missed_datetime_format: &'static str,
    pub member: &'static str,
    pub missed_reason: fn(MissedReason) -> &'static str,
    pub phase: fn(CallPhase) -> &'static str,
    pub error: fn(Error) -> &'static str,
    pub ended: fn(EndReason) -> &'static str,
}

#[derive(Default)]
pub(super) struct Panel {
    pub(super) snapshot: Snapshot,
    pub(super) voice_page: bool,
    pub(super) inline_height: Option<f32>,
    toolbar_until: Option<std::time::Instant>,
    toolbar_hovered: bool,
    pub(super) selection: Option<selection::Selection>,
    pub(super) streams_only: bool,
    pub(super) layout_pending: bool,
    pub(super) tile_menu: Option<TileKey>,
    pub(super) missed_open: bool,
    pub(super) missed: Option<Vec<MissedCall>>,
    pub(super) grid: crate::calls::Model,
}

pub(super) fn missed_calls<Workspace, Exporter>(
    state: &MainWindow<Workspace, Exporter>,
) -> Option<Element<'_, Message>> {
    if !state.call_panel.missed_open || state.call_panel.snapshot.incoming.is_some() {
        return None;
    }
    let copy = state.copy.call;
    let mut body = column![text(copy.missed).size(23)].spacing(14);
    if let Some(calls) = &state.call_panel.missed {
        if calls.is_empty() {
            body = body.push(text(copy.no_missed).color(appearance::MUTED));
        } else {
            let mut entries = Column::new().spacing(12);
            for call in calls {
                let name = if call.name.is_empty() {
                    copy.member
                } else {
                    &call.name
                };
                let source = match call.source {
                    Source::Contact => copy.missed_contact,
                    Source::Room => copy.missed_room,
                };
                let date = i64::try_from(call.timestamp)
                    .ok()
                    .and_then(|seconds| jiff::Timestamp::from_second(seconds).ok())
                    .map(|at| {
                        at.to_zoned(state.time_zone.clone())
                            .strftime(copy.missed_datetime_format)
                            .to_string()
                    })
                    .unwrap_or_default();
                entries = entries.push(
                    column![
                        row![
                            text(name),
                            space::horizontal(),
                            text(date).size(13).color(appearance::MUTED)
                        ],
                        text(format!("{source} · {}", (copy.missed_reason)(call.reason)))
                            .size(13)
                            .color(appearance::MUTED),
                    ]
                    .spacing(4),
                );
            }
            body = body.push(container(scrollable(entries).height(Length::Shrink)).max_height(350));
        }
    }
    body = body.push(row![
        space::horizontal(),
        button(state.copy.settings.done)
            .style(appearance::accent)
            .on_press(Message::CloseMissedCalls)
    ]);
    Some(
        container(body)
            .width(490)
            .padding(20)
            .style(appearance::dialog)
            .into(),
    )
}

impl Panel {
    pub(super) fn remove_stream_focus(&mut self, peer: &str) {
        self.grid
            .update(crate::calls::Message::StreamRemovedFromGrid(peer));
    }

    pub(super) fn new(streams_only: bool) -> Self {
        Self {
            streams_only,
            ..Self::default()
        }
    }

    pub(super) fn reset_stage(&mut self) {
        self.grid.update(crate::calls::Message::CallEnded);
        self.tile_menu = None;
        self.voice_page = false;
        self.toolbar_until = None;
        self.toolbar_hovered = false;
    }

    pub(super) fn toolbar_visible(&self) -> bool {
        self.toolbar_until.is_some() || self.toolbar_hovered
    }

    pub(super) fn toolbar_needs_tick(&self) -> bool {
        self.toolbar_until.is_some() && !self.toolbar_hovered
    }

    pub(super) fn reveal_toolbar(&mut self) {
        self.toolbar_until =
            Some(std::time::Instant::now() + std::time::Duration::from_millis(2500));
    }

    pub(super) fn hover_toolbar(&mut self, hovered: bool) {
        self.toolbar_hovered = hovered;
        self.reveal_toolbar();
    }

    pub(super) fn expire_toolbar(&mut self, now: std::time::Instant) {
        if !self.toolbar_hovered && self.toolbar_until.is_some_and(|until| now >= until) {
            self.toolbar_until = None;
        }
    }

    pub(super) fn clear_toolbar(&mut self) {
        self.toolbar_until = None;
        self.toolbar_hovered = false;
    }
}

pub(super) fn inline<Workspace: RoomWorkspace, Exporter>(
    state: &MainWindow<Workspace, Exporter>,
    preferred_grid_height: Option<f32>,
    modal_visible: bool,
) -> Element<'_, Message> {
    let stage = column![
        stage::view(state, preferred_grid_height, modal_visible),
        container(toolbar_dock(state, false))
            .center_x(Length::Fill)
            .padding(Padding::from([0.0, 10.0]).bottom(6.0)),
    ];
    let mut pane = column![
        container(stage)
            .width(Length::Fill)
            .style(appearance::stage)
    ];
    if preferred_grid_height.is_some() {
        pane = if modal_visible {
            pane.push(space().height(pane_resize::THICKNESS))
        } else {
            pane.push(pane_resize::call_stage())
        };
    }
    pane.width(Length::Fill).into()
}

pub(super) fn fullscreen_view<Workspace: RoomWorkspace, Exporter>(
    state: &MainWindow<Workspace, Exporter>,
    modal_visible: bool,
) -> Element<'_, Message> {
    let controls: Element<'_, Message> = if state.call_panel.toolbar_visible() || modal_visible {
        container(
            mouse_area(toolbar_dock(state, true))
                .on_enter(Message::CallGridPointer(true))
                .on_exit(Message::CallGridPointer(false)),
        )
        .center_x(Length::Fill)
        .padding(Padding::from([0.0, 12.0]).top(6.0))
        .into()
    } else {
        space().height(54).into()
    };
    container(column![stage::view(state, None, modal_visible), controls,])
        .padding(Padding::ZERO.bottom(14))
        .width(Length::Fill)
        .height(Length::Fill)
        .style(appearance::stage)
        .into()
}

fn toolbar_dock<Workspace: RoomWorkspace, Exporter>(
    state: &MainWindow<Workspace, Exporter>,
    fullscreen: bool,
) -> Element<'_, Message> {
    responsive(move |available| {
        let compact = available.width
            < if state.screen_share.is_sharing() || state.call_panel.grid.focused_stream().is_some()
            {
                860.0
            } else {
                720.0
            };
        let button_size = if compact {
            ((available.width - 40.0) / 11.0).clamp(16.0, 34.0)
        } else {
            34.0
        };
        container(
            container(toolbar(state, fullscreen, compact, button_size))
                .padding([7, 10])
                .style(|theme| appearance::surface(theme).border(iced::border::rounded(12))),
        )
        .center_x(Length::Fill)
        .into()
    })
    .height(48)
    .into()
}

fn toolbar<Workspace: RoomWorkspace, Exporter>(
    state: &MainWindow<Workspace, Exporter>,
    fullscreen: bool,
    compact: bool,
    button_size: f32,
) -> Element<'_, Message> {
    use crate::localization::tr;
    use appearance::Icon;

    let call_icon = |kind, active, hint, action| {
        appearance::sized_call_icon(kind, active, hint, action, button_size)
    };
    let copy = state.copy.call;
    let voice = state.voice;
    let connected = state.room.is_some() && state.transition.is_none();
    let available = voice.channel.is_some() && !state.voice_pending;
    let mut controls = row![]
        .spacing(if compact { 2 } else { 4 })
        .align_y(Alignment::Center);
    if fullscreen {
        controls = controls.push(call_icon(
            Icon::Back,
            false,
            tr!(back_to_chat),
            Some(Message::ReturnToChat),
        ));
    }
    controls = controls
        .push(call_icon(
            if voice.muted { Icon::MicOff } else { Icon::Mic },
            voice.muted,
            tr!(toggle_microphone),
            available.then_some(Message::CallVoice(VoiceRequest::SetMuted(!voice.muted))),
        ))
        .push(call_icon(
            if voice.deafened {
                Icon::AudioOff
            } else {
                Icon::Headphones
            },
            voice.deafened,
            tr!(toggle_all_sound),
            available.then_some(Message::CallVoice(VoiceRequest::SetDeafened(
                !voice.deafened,
            ))),
        ))
        .push(
            state
                .screen_share
                .call_controls(&state.members, connected, compact, button_size)
                .map(Message::ScreenShare),
        );
    if voice.channel.is_some() {
        controls = controls.push(call_icon(
            Icon::Hangup,
            true,
            tr!(disconnect_from_call),
            Some(Message::Call(Request::End)),
        ));
    } else {
        let join = (connected && !state.voice_pending).then_some(Message::Voice(
            VoiceRequest::Join(state.selected_voice_channel()),
        ));
        controls = if compact {
            controls.push(call_icon(Icon::Phone, false, copy.join_voice, join))
        } else {
            controls.push(
                button(text(copy.join_voice).size(14))
                    .style(appearance::accent)
                    .on_press_maybe(join),
            )
        };
    }

    let mut view_options = row![]
        .spacing(if compact { 2 } else { 10 })
        .align_y(Alignment::Center);
    let chat = super::game_overlay::Action::ToggleChat;
    let overlay = super::game_overlay::Action::Toggle;
    let toggle_streams = (!state.call_panel.layout_pending)
        .then_some(Message::CallStreamsOnly(!state.call_panel.streams_only));
    if compact {
        if !fullscreen {
            view_options = view_options.push(call_icon(
                Icon::Chat,
                state.overlay.show_call_chat,
                state.copy.overlay.show_call_chat,
                Some(Message::Overlay(chat)),
            ));
        }
        view_options = view_options
            .push(call_icon(
                Icon::Overlay,
                state.overlay.preferences.enabled,
                state.copy.overlay.overlay,
                Some(Message::Overlay(overlay)),
            ))
            .push(call_icon(
                Icon::StreamFilter,
                state.call_panel.streams_only,
                copy.streams_only,
                toggle_streams,
            ));
    } else {
        if !fullscreen {
            view_options = view_options.push(
                checkbox(state.overlay.show_call_chat)
                    .label(state.copy.overlay.show_call_chat)
                    .size(16)
                    .text_size(13)
                    .spacing(6)
                    .on_toggle(|_| Message::Overlay(super::game_overlay::Action::ToggleChat))
                    .style(appearance::fields::checkbox),
            );
        }
        view_options = view_options
            .push(
                button(text(state.copy.overlay.overlay).size(13))
                    .style(if state.overlay.preferences.enabled {
                        appearance::selected_tab
                    } else {
                        appearance::link
                    })
                    .on_press(Message::Overlay(super::game_overlay::Action::Toggle)),
            )
            .push(
                checkbox(state.call_panel.streams_only)
                    .label(copy.streams_only)
                    .size(16)
                    .text_size(13)
                    .spacing(6)
                    .style(appearance::fields::checkbox)
                    .on_toggle_maybe(
                        (!state.call_panel.layout_pending).then_some(Message::CallStreamsOnly),
                    ),
            );
    }
    let view_options = view_options
        .push(call_icon(
            Icon::Fullscreen,
            false,
            if fullscreen {
                copy.exit_fullscreen
            } else {
                copy.fullscreen
            },
            Some(Message::CallFullscreen),
        ))
        .push(state.call_panel.grid.focused_stream().map(|_| {
            let action = Message::CallStage(stage::Action::ShowAll);
            if compact {
                call_icon(Icon::Grid, false, copy.show_all, Some(action))
            } else {
                button(text(copy.show_all).size(13))
                    .style(appearance::link)
                    .on_press(action)
                    .into()
            }
        }));

    row![controls, view_options]
        .spacing(if compact { 4 } else { 12 })
        .align_y(Alignment::Center)
        .into()
}

pub(super) fn dialog<Workspace: RoomWorkspace, Exporter>(
    state: &MainWindow<Workspace, Exporter>,
) -> Option<Element<'_, Message>> {
    let copy = state.copy.call;
    selection::view(state, copy)
        .or_else(|| {
            state
                .participant_voice
                .dialog(&state.members, copy.participant_voice)
                .map(|dialog| dialog.map(Message::ParticipantVoice))
        })
        .or_else(|| stage::menu(state))
}

pub(super) fn incoming<Workspace, Exporter>(
    state: &MainWindow<Workspace, Exporter>,
) -> Option<Element<'_, Message>> {
    let call = state.call_panel.snapshot.incoming.as_ref()?;
    let copy = state.copy.call;
    let room = if call.private_call {
        copy.private_call
    } else {
        call.room_name
            .as_deref()
            .or_else(|| state.room.as_ref().map(|room| room.title.as_str()))
            .unwrap_or(copy.title)
    };
    let channel = state.copy.voice.channels[channel_index(call.channel)];
    let mut details = column![
        text(copy.incoming).size(14).color(appearance::MUTED),
        appearance::avatar(&call.name, &call.name, None, 64.0),
        text(&call.name).size(24).font(Font {
            weight: font::Weight::Semibold,
            ..Font::DEFAULT
        }),
        text((copy.invitation_details)(room, channel))
            .size(14)
            .color(appearance::MUTED)
            .align_x(Alignment::Center),
    ]
    .align_x(Alignment::Center)
    .spacing(10);
    if call.replaces_voice {
        details = details.push(text(copy.switch_voice).color(appearance::MUTED));
    }
    details = details.push(
        container(
            row![
                button(copy.decline)
                    .padding([8, 14])
                    .style(appearance::danger)
                    .on_press(Message::Call(Request::Answer {
                        invitation: call.invitation,
                        accept: false,
                    })),
                button(copy.accept)
                    .padding([8, 14])
                    .style(appearance::success)
                    .on_press(Message::Call(Request::Answer {
                        invitation: call.invitation,
                        accept: true,
                    })),
            ]
            .spacing(8),
        )
        .padding(Padding::ZERO.top(12)),
    );
    Some(
        container(details)
            .width(380)
            .padding(24)
            .style(appearance::dialog)
            .into(),
    )
}

pub(super) fn outgoing<Workspace, Exporter>(
    state: &MainWindow<Workspace, Exporter>,
) -> Option<Element<'_, Message>> {
    let snapshot = &state.call_panel.snapshot;
    let copy = state.copy.call;
    if !snapshot.preparing && snapshot.outgoing.is_empty() {
        return None;
    }
    let mut body = column![text(crate::localization::tr!(call_invites)).size(17)].spacing(8);
    if snapshot.preparing {
        body = body.push(text(copy.preparing).color(appearance::MUTED));
    }
    if !snapshot.outgoing.is_empty() {
        let mut calls = Column::with_capacity(snapshot.outgoing.len()).spacing(6);
        for call in &snapshot.outgoing {
            let target = call.target.clone();
            let call_id = call.call_id.clone();
            let (label, request) = if call.phase.active() {
                (copy.cancel_invite, Request::Cancel { target, call_id })
            } else {
                (copy.hide, Request::Dismiss { target, call_id })
            };
            let color = match call.phase {
                CallPhase::Accepted => appearance::ONLINE,
                CallPhase::Unreachable => appearance::DANGER,
                _ => appearance::TEXT,
            };
            calls = calls.push(
                row![
                    column![
                        text(&call.name),
                        text((copy.phase)(call.phase)).size(13).color(color)
                    ]
                    .spacing(3)
                    .width(Length::Fill),
                    button(text(label).size(13))
                        .style(appearance::link)
                        .on_press(Message::Call(request)),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            );
        }
        body = body.push(
            container(
                scrollable(calls)
                    .style(appearance::fields::scrollable)
                    .height(Length::Shrink),
            )
            .max_height(280),
        );
    }
    let card = container(body)
        .padding(12)
        .width(360)
        .style(appearance::dialog);
    Some(
        container(card)
            .align_x(Alignment::End)
            .width(Length::Fill)
            .padding(Padding::ZERO.top(70).horizontal(18))
            .into(),
    )
}

fn channel_index(channel: VoiceChannel) -> usize {
    match channel {
        VoiceChannel::General => 0,
        VoiceChannel::Games => 1,
        VoiceChannel::Chill => 2,
    }
}
