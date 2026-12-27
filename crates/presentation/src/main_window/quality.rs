use super::{MainWindow, Message, appearance};
use crate::localization::tr;
use campfire_application::{
    media_statistics::{MediaRoute, SendPressureSample, ViewerConnection},
    room::RoomWorkspace,
    voice::quality::Snapshot,
};
use iced::{
    Alignment, Color, Element, Length,
    widget::{column, container, row, rule, scrollable, text},
};

/// Metrics change about once a second. Avoid a linear lookup plus several
/// localized allocations for every participant on every video redraw.
#[derive(Default)]
pub(super) struct State {
    snapshot: Snapshot,
    labels: std::collections::HashMap<String, ConnectionLabel>,
}

pub(super) struct ConnectionLabel {
    pub(super) route: String,
    pub(super) loss: String,
    pub(super) color: Color,
}

impl State {
    pub(super) fn replace(&mut self, snapshot: Snapshot) {
        let changed = self.snapshot.connections != snapshot.connections;
        self.snapshot = snapshot;
        if changed {
            self.refresh_labels();
        }
    }

    pub(super) fn refresh_labels(&mut self) {
        self.labels.clear();
        self.labels
            .extend(self.snapshot.connections.iter().map(|connection| {
                let (loss, color) = loss_text(connection.network);
                let route = connection_text(connection.network);
                (
                    connection.peer.clone(),
                    ConnectionLabel { route, loss, color },
                )
            }));
    }

    pub(super) fn label(&self, peer: &str) -> Option<&ConnectionLabel> {
        self.labels.get(peer)
    }
}

fn connection_text(network: ViewerConnection) -> String {
    let route = match network.route {
        Some(MediaRoute::Direct) => tr!(iced_share_route_direct),
        _ => tr!(iced_share_route_unknown),
    };
    let delay = network.rtt_ms.map_or("—".into(), |milliseconds| {
        tr!(room_quality_ms, value = milliseconds)
    });
    format!("{route} · {delay}")
}

fn loss_text(network: ViewerConnection) -> (String, Color) {
    let (Some(delay), Some(loss)) = (network.rtt_ms, network.outbound_loss_basis_points) else {
        return (tr!(room_quality_waiting).into(), appearance::MUTED);
    };
    let (label, color) = if delay >= 300 || loss >= 500 {
        (tr!(room_quality_poor), appearance::DANGER)
    } else if delay >= 150 || loss >= 100 {
        (tr!(room_quality_fair), Color::from_rgb(0.99, 0.72, 0.38))
    } else {
        (tr!(room_quality_good), appearance::ONLINE)
    };
    let percent = format!("{:.1}", f32::from(loss) / 100.0);
    (
        tr!(room_quality_loss, quality = label, loss = percent),
        color,
    )
}

pub(super) fn view<Workspace: RoomWorkspace, Exporter>(
    state: &MainWindow<Workspace, Exporter>,
) -> Element<'_, Message> {
    let snapshot = &state.quality.snapshot;
    let name = |peer: &str| state.members.find(peer).map(|member| member.name.as_str());
    let mut body = column![text(tr!(room_quality_network)).size(16)].spacing(8);
    for connection in &snapshot.connections {
        let (Some(peer), Some(label)) = (
            name(&connection.peer),
            state.quality.label(&connection.peer),
        ) else {
            continue;
        };
        body = body.push(
            column![
                text(peer)
                    .size(15)
                    .wrapping(iced::widget::text::Wrapping::WordOrGlyph),
                text(&label.route).size(13),
                text(&label.loss).size(13).color(label.color),
            ]
            .width(Length::Fill)
            .spacing(3),
        );
    }
    if snapshot.connections.is_empty() {
        body = body.push(
            text(tr!(room_quality_no_peers))
                .size(13)
                .color(appearance::MUTED),
        );
    }
    body = body
        .push(rule::horizontal(1))
        .push(text(tr!(room_quality_voice)).size(16));
    if snapshot.listeners.is_empty() {
        body = body.push(
            text(tr!(room_quality_waiting))
                .size(13)
                .color(appearance::MUTED),
        );
    }
    for listener in &snapshot.listeners {
        let Some(peer) = name(&listener.peer) else {
            continue;
        };
        body = body.push(
            text(tr!(room_quality_listener, name = peer))
                .size(14)
                .wrapping(iced::widget::text::Wrapping::WordOrGlyph),
        );
        for reception in &listener.reception {
            let Some(speaker) = name(&reception.speaker) else {
                continue;
            };
            let playout = reception.playout;
            let delay = reception
                .rtt_ms
                .map_or_else(|| "—".into(), |milliseconds| milliseconds.to_string());
            body = body.push(
                column![
                    text(tr!(
                        room_quality_voice_timing,
                        speaker = speaker,
                        rtt = delay,
                        jitter = playout.jitter_ms,
                        queued = playout.queued_ms,
                        target = playout.target_buffer_ms
                    ))
                    .size(13),
                    text(tr!(
                        room_quality_voice_loss,
                        late = playout.late_packets,
                        recovered = playout.concealed_frames,
                        trimmed = playout.trimmed_packets
                    ))
                    .size(12)
                    .color(appearance::MUTED),
                ]
                .spacing(3),
            );
        }
    }
    let outgoing = state.screen_share.outgoing_statistics();
    if outgoing.is_some() || !snapshot.streams.is_empty() {
        body = body
            .push(rule::horizontal(1))
            .push(text(tr!(room_quality_streams)).size(16));
        if let Some(outgoing) = outgoing {
            body = body
                .push(text(tr!(room_quality_own_stream)).size(14))
                .push(Element::from(outgoing).map(Message::ScreenShare));
            if let Some(sample) = snapshot
                .streams
                .iter()
                .find(|stream| stream.local)
                .and_then(|stream| stream.pressure)
            {
                body = body.push(send_pressure(sample));
            }
        }
        for stream in snapshot.streams.iter().filter(|stream| !stream.local) {
            let Some(peer) = name(&stream.peer) else {
                continue;
            };
            body = body.push(
                text(peer)
                    .size(14)
                    .wrapping(iced::widget::text::Wrapping::WordOrGlyph),
            );
            if let Some(playback) = state.screen_share.playback_statistics(&stream.peer) {
                body = body.push(playback.map(Message::ScreenShare));
            } else if let Some(source) = stream.source {
                body = body.push(
                    state
                        .screen_share
                        .source_statistics(source)
                        .map(Message::ScreenShare),
                );
            } else {
                body = body.push(
                    text(tr!(room_quality_waiting))
                        .size(13)
                        .color(appearance::MUTED),
                );
            }
            if let Some(sample) = stream.pressure {
                body = body.push(send_pressure(sample));
            }
        }
    }
    container(
        column![
            container(
                row![
                    text(tr!(room_quality_title)).size(16).width(Length::Fill),
                    appearance::icon_button(
                        appearance::Icon::Close,
                        appearance::MUTED,
                        tr!(close),
                        Some(Message::CloseQuality)
                    ),
                ]
                .spacing(6)
                .align_y(Alignment::Center)
            )
            .padding([0, 12])
            .center_y(super::navigation::HEADER_HEIGHT)
            .width(Length::Fill),
            rule::horizontal(1).style(appearance::rule_style),
            scrollable(container(body).padding([12, 14]).width(Length::Fill))
                .direction(iced::widget::scrollable::Direction::Vertical(
                    appearance::fields::sidebar_scrollbar()
                ))
                .width(Length::Fill)
                .height(Length::Fill)
                .style(appearance::fields::scrollable),
        ]
        .height(Length::Fill),
    )
    .width(state.quality_width())
    .height(Length::Fill)
    .style(appearance::sidebar)
    .into()
}

fn send_pressure(sample: SendPressureSample) -> Element<'static, Message> {
    text(tr!(
        room_quality_send_pressure,
        blocked = sample.blocked_writes,
        delay = sample.delay_samples,
        loss = sample.loss_samples
    ))
    .size(13)
    .into()
}
