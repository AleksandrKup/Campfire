use super::{MainWindow, Message, appearance};
use campfire_application::{
    calls::{CallPhase, EndReason, Error, MissedCall, MissedReason, Request, Snapshot, Source},
    room::{
        RoomWorkspace, VoiceChannel, VoiceRequest,
        layout::{self, TileKey},
    },
};
use iced::{
    Alignment, Element, Length, Task,
    widget::{Column, button, checkbox, column, container, row, scrollable, space, stack, text},
    window,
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
    pub member: &'static str,
    pub missed_reason: fn(MissedReason) -> &'static str,
    pub phase: fn(CallPhase) -> &'static str,
    pub error: fn(Error) -> &'static str,
    pub ended: fn(EndReason) -> &'static str,
}

#[derive(Default)]
pub(super) struct Panel {
    pub(super) snapshot: Snapshot,
    pub(super) error: Option<Error>,
    pub(super) id: Option<window::Id>,
    pub(super) selection: Option<selection::Selection>,
    pub(super) streams_only: bool,
    pub(super) layout_pending: bool,
    pub(super) layout_error: Option<layout::Error>,
    pub(super) tile_menu: Option<TileKey>,
    pub(super) missed_open: bool,
    pub(super) missed: Option<Vec<MissedCall>>,
    grid: crate::calls::Model,
}

pub(super) fn missed_calls<Workspace, Exporter>(
    state: &MainWindow<Workspace, Exporter>,
) -> Option<Element<'_, Message>> {
    if !state.call_window.missed_open || state.call_window.snapshot.incoming.is_some() {
        return None;
    }
    let copy = state.copy.call;
    let mut body = column![text(copy.missed).size(23)].spacing(14);
    if let Some(calls) = &state.call_window.missed {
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
                            .strftime("%d.%m.%Y %H:%M")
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
        self.grid.update(crate::calls::Message::ClearFocus);
        self.tile_menu = None;
        self.layout_error = None;
    }

    pub(super) fn escape_stage(&mut self) -> Task<Message> {
        if self.tile_menu.take().is_some() {
            return Task::none();
        }
        if self.grid.is_fullscreen() {
            return self.fullscreen(true);
        }
        self.grid.update(crate::calls::Message::ClearFocus);
        Task::none()
    }

    pub(super) fn sync(&mut self, in_voice: bool) -> Task<Message> {
        let visible = in_voice
            || self.snapshot.preparing
            || self.snapshot.incoming.is_some()
            || self
                .snapshot
                .outgoing
                .iter()
                .any(|call| call.phase.active());
        match (visible, self.id) {
            (true, None) => {
                let (id, opened) = window::open(window::Settings {
                    size: iced::Size::new(780.0, 500.0),
                    min_size: Some(iced::Size::new(565.0, 350.0)),
                    exit_on_close_request: false,
                    ..window::Settings::default()
                });
                self.id = Some(id);
                #[cfg(windows)]
                return opened.then(|id| {
                    crate::live_video::window_handle(id)
                        .map(move |handle| Message::VideoWindow(id, handle))
                });
                #[cfg(not(windows))]
                opened.discard()
            }
            (false, Some(id)) => {
                self.id = None;
                self.grid.update(crate::calls::Message::CallEnded);
                self.tile_menu = None;
                window::close(id)
            }
            _ => Task::none(),
        }
    }

    pub(super) fn close_request(&self) -> Request {
        self.snapshot
            .incoming
            .as_ref()
            .map_or(Request::End, |call| Request::Answer {
                invitation: call.invitation,
                accept: false,
            })
    }

    pub(super) fn fullscreen(&mut self, exit: bool) -> Task<Message> {
        let Some(id) = self.id else {
            return Task::none();
        };
        let message = if exit {
            crate::calls::Message::ExitFullscreen
        } else {
            crate::calls::Message::ToggleFullscreen
        };
        match self.grid.update(message) {
            Some(effect) => window::set_mode(
                id,
                if effect.enabled {
                    window::Mode::Fullscreen
                } else {
                    window::Mode::Windowed
                },
            ),
            None => Task::none(),
        }
    }
}

pub(super) fn view<Workspace: RoomWorkspace, Exporter>(
    state: &MainWindow<Workspace, Exporter>,
) -> Element<'_, Message> {
    let copy = state.copy.call;
    let voice = state.voice;
    let available = voice.channel.is_some() && !state.voice_pending;
    let title = state
        .room
        .as_ref()
        .map_or(copy.title, |room| room.title.as_str());
    let fullscreen = if state.call_window.grid.is_fullscreen() {
        copy.exit_fullscreen
    } else {
        copy.fullscreen
    };
    let mut header = column![text(title).size(25)].spacing(4);
    if let Some(channel) = voice.channel {
        header = header
            .push(text(state.copy.voice.channels[channel_index(channel)]).color(appearance::MUTED));
    }
    let mut details = Column::new().spacing(14).width(Length::Fill);
    if let Some(call) = &state.call_window.snapshot.incoming {
        let room = if call.private_call {
            copy.private_call
        } else {
            call.room_name
                .as_deref()
                .or_else(|| state.room.as_ref().map(|room| room.title.as_str()))
                .unwrap_or(copy.title)
        };
        let channel = state.copy.voice.channels[channel_index(call.channel)];
        let mut invitation = column![
            text(copy.incoming).color(appearance::MUTED),
            text(&call.name).size(23),
            text((copy.invitation_details)(room, channel)),
        ]
        .spacing(9);
        if call.replaces_voice {
            invitation = invitation.push(text(copy.switch_voice).color(appearance::MUTED));
        }
        details = details.push(
            container(
                invitation.push(
                    row![
                        button(copy.accept)
                            .style(appearance::accent)
                            .on_press(Message::Call(Request::Answer {
                                invitation: call.invitation,
                                accept: true
                            })),
                        button(copy.decline)
                            .style(appearance::quiet)
                            .on_press(Message::Call(Request::Answer {
                                invitation: call.invitation,
                                accept: false
                            })),
                    ]
                    .spacing(8),
                ),
            )
            .width(Length::Fill)
            .padding(18)
            .style(|theme| appearance::card(theme, 10.0)),
        );
    }
    if state.call_window.snapshot.preparing {
        details = details.push(text(copy.preparing).color(appearance::MUTED));
    }
    for call in &state.call_window.snapshot.outgoing {
        let target = call.target.clone();
        let call_id = call.call_id.clone();
        let (label, request) = if call.phase.active() {
            (copy.cancel_invite, Request::Cancel { target, call_id })
        } else {
            (copy.hide, Request::Dismiss { target, call_id })
        };
        details = details.push(
            row![
                text(&call.name),
                space::horizontal(),
                text((copy.phase)(call.phase)).color(appearance::MUTED),
                button(label)
                    .style(appearance::quiet)
                    .on_press(Message::Call(request)),
            ]
            .align_y(Alignment::Center)
            .spacing(8),
        );
    }
    let mut controls =
        row![
            button(state.copy.voice.microphone)
                .style(if voice.muted {
                    appearance::quiet
                } else {
                    appearance::accent
                })
                .on_press_maybe(
                    available.then_some(Message::CallVoice(VoiceRequest::SetMuted(!voice.muted)))
                ),
            button(state.copy.voice.sound)
                .style(if voice.deafened {
                    appearance::quiet
                } else {
                    appearance::accent
                })
                .on_press_maybe(available.then_some(Message::CallVoice(
                    VoiceRequest::SetDeafened(!voice.deafened)
                ))),
            button(state.copy.overlay.overlay)
                .style(if state.overlay.preferences.enabled {
                    appearance::accent
                } else {
                    appearance::quiet
                })
                .on_press_maybe(
                    voice
                        .channel
                        .is_some()
                        .then_some(Message::Overlay(super::game_overlay::Action::Toggle))
                ),
            state
                .screen_share
                .call_controls(state.room.is_some())
                .map(Message::ScreenShare),
            button(state.copy.voice.leave)
                .style(appearance::danger)
                .on_press(Message::Call(Request::End)),
        ]
        .align_y(Alignment::Center)
        .spacing(8);
    if state.call_window.grid.is_fullscreen() {
        controls = controls.push(appearance::icon_button(
            appearance::Icon::Chat,
            appearance::MUTED,
            crate::localization::tr!(back_to_chat),
            Some(Message::ReturnToChat),
        ));
    }
    let mut body = column![
        row![
            header,
            space::horizontal(),
            checkbox(state.call_window.streams_only)
                .label(copy.streams_only)
                .on_toggle_maybe(
                    (!state.call_window.layout_pending).then_some(Message::CallStreamsOnly)
                ),
            checkbox(state.overlay.show_call_chat)
                .label(state.copy.overlay.show_call_chat)
                .on_toggle(|_| Message::Overlay(super::game_overlay::Action::ToggleChat)),
            button(fullscreen)
                .style(appearance::quiet)
                .on_press(Message::CallFullscreen),
            button(copy.choose)
                .style(appearance::quiet)
                .on_press_maybe(state.room.is_some().then_some(Message::ChooseCall)),
        ]
        .spacing(8)
        .align_y(Alignment::Center)
    ]
    .spacing(8)
    .height(Length::Fill)
    .width(Length::Fill);
    if state.call_window.grid.focused_stream().is_some() {
        body = body.push(
            button(copy.show_all)
                .style(appearance::quiet)
                .on_press(Message::CallStage(stage::Action::ShowAll)),
        );
    }
    if state.call_window.snapshot.incoming.is_some()
        || state.call_window.snapshot.preparing
        || !state.call_window.snapshot.outgoing.is_empty()
    {
        body = body.push(container(scrollable(details)).max_height(230));
    }
    let modal = selection::view(state, copy)
        .or_else(|| {
            state
                .participant_voice
                .dialog(&state.members, copy.participant_voice)
                .map(|dialog| dialog.map(Message::ParticipantVoice))
        })
        .or_else(|| {
            state
                .screen_share
                .call_dialog(&state.members)
                .map(|dialog| dialog.map(Message::ScreenShare))
        })
        .or_else(|| stage::menu(state));
    body = body.push(stage::view(state, modal.is_some()));
    if let Some(error) = state.call_window.error {
        body = body.push(text((copy.error)(error)).color(appearance::MUTED));
    }
    if let Some(error) = state.call_window.layout_error {
        body = body.push(text((copy.layout_error)(error)).color(appearance::MUTED));
    }
    body = body.push(
        controls
            .width(Length::Fill)
            .wrap()
            .align_x(Alignment::Center),
    );
    let body = container(body)
        .padding(8)
        .width(Length::Fill)
        .height(Length::Fill)
        .style(appearance::chat);
    let mut layers = stack![body].width(Length::Fill).height(Length::Fill);
    if let Some(modal) = modal {
        layers = layers.push(appearance::modal_overlay(modal));
    }
    layers.into()
}

fn channel_index(channel: VoiceChannel) -> usize {
    match channel {
        VoiceChannel::General => 0,
        VoiceChannel::Games => 1,
        VoiceChannel::Chill => 2,
    }
}
