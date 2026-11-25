use super::Campfire;
use crate::localization::tr;
use crate::networking::{
    connection_status::Route,
    room::{
        MAX_VIEWER_STREAM_SAMPLES, Member, Presence, StreamPressure, ViewerStreamDrops,
        ViewerStreamSample, VoiceLinkSample,
    },
};
use campfire_application::media_statistics::{VideoStatistics, VideoSummary};
use eframe::egui;
use std::time::{Duration, Instant};

const SAMPLE_INTERVAL: Duration = Duration::from_secs(1);
const SAMPLE_EXPIRY: Duration = Duration::from_secs(4);

impl Campfire {
    pub(super) fn refresh_media_samples(&mut self, presence: &mut Presence) {
        if self.playback.is_empty() && !self.call.in_voice {
            self.room.viewer_drop_totals.clear();
            return;
        }
        let previous = &self.room.last_presence;
        if self.room.media_sample_tick.elapsed() < SAMPLE_INTERVAL {
            if !self.playback.is_empty() {
                presence.viewer_stream_samples = previous.viewer_stream_samples.clone();
            }
            if self.call.in_voice {
                presence.voice_link_samples = previous.voice_link_samples.clone();
            }
            if !presence.viewer_stream_samples.is_empty() || !presence.voice_link_samples.is_empty()
            {
                presence.media_sample_id = previous.media_sample_id;
            }
            return;
        }
        let now = Instant::now();
        self.room.media_sample_tick = now;
        self.room
            .viewer_drop_totals
            .retain(|publisher, _| self.playback.is_watching(&publisher.to_string()));
        presence.viewer_stream_samples = self
            .playback
            .sources()
            .filter_map(|(publisher_id, player)| {
                let publisher = publisher_id.parse().ok()?;
                let sample = player.statistics().playback_sample();
                let totals = ViewerStreamDrops::from(sample.dropped);
                let dropped = self
                    .room
                    .viewer_drop_totals
                    .insert(publisher, totals)
                    .map_or_else(ViewerStreamDrops::default, |previous| {
                        totals.since(previous)
                    });
                let network = self
                    .room
                    .connection_status
                    .get(publisher_id)
                    .filter(|status| status.observed_at.elapsed() < SAMPLE_EXPIRY);
                Some(ViewerStreamSample {
                    publisher,
                    received_fps: sample.received_fps,
                    decoded_fps: sample.decoded_fps,
                    presented_fps: sample.presented_fps,
                    received_kbps: sample.received_kbps,
                    rtt_ms: network
                        .and_then(|status| status.round_trip)
                        .map(|trip| trip.as_millis().min(u32::MAX.into()) as u32),
                    outbound_loss_basis_points: network
                        .and_then(|status| status.transport_loss)
                        .map(|loss| (loss.percent() * 100.0).round() as u16),
                    route: network.map(|status| status.route),
                    dropped,
                })
            })
            .take(MAX_VIEWER_STREAM_SAMPLES)
            .collect();
        if self.call.in_voice
            && !self.call.deafened
            && let Some(links) = self
                .call
                .audio
                .as_ref()
                .and_then(|audio| audio.voice_playout_statistics(now))
        {
            presence.voice_link_samples = links
                .into_iter()
                .filter_map(|(peer, playout)| {
                    let speaker = peer.parse().ok()?;
                    let rtt_ms = self
                        .room
                        .connection_status
                        .get(&peer)
                        .filter(|status| status.observed_at.elapsed() < SAMPLE_EXPIRY)
                        .and_then(|status| status.round_trip)
                        .map(|trip| trip.as_millis().min(u32::MAX.into()) as u32);
                    Some(VoiceLinkSample {
                        speaker,
                        playout,
                        rtt_ms,
                    })
                })
                .take(MAX_VIEWER_STREAM_SAMPLES)
                .collect();
        }
        if !presence.viewer_stream_samples.is_empty() || !presence.voice_link_samples.is_empty() {
            presence.media_sample_id = Some(previous.media_sample_id.unwrap_or(0).wrapping_add(1));
        }
    }

    pub(super) fn media_sample_is_current(&self, member: iroh::EndpointId) -> bool {
        self.room
            .media_sample_received
            .get(&member)
            .is_some_and(|(_, updated)| updated.elapsed() < SAMPLE_EXPIRY)
    }

    pub(super) fn observe_media_samples(&mut self, members: &[Member]) {
        let now = Instant::now();
        self.room.media_sample_received.retain(|viewer, _| {
            members.iter().any(|member| {
                member.address.id == *viewer && member.presence.media_sample_id.is_some()
            })
        });
        for member in members {
            if let Some(sample) = member.presence.media_sample_id {
                let observed = self
                    .room
                    .media_sample_received
                    .entry(member.address.id)
                    .or_insert((sample, now));
                if observed.0 != sample {
                    *observed = (sample, now);
                }
            }
        }
    }

    pub(super) fn draw_viewer_stream_stats(
        &self,
        interface: &mut egui::Ui,
        publisher: &Member,
        own_stream: bool,
    ) {
        interface.separator();
        interface.strong(tr!(by_viewer));
        let publisher_id = publisher.address.id;
        let source = if own_stream {
            self.sharing
                .as_ref()
                .map(|share| share.statistics().encoded_fps())
        } else {
            publisher.presence.stream_encoded_fps
        };
        let target = if own_stream {
            Some(self.settings.screen_frames_per_second)
        } else {
            publisher.presence.stream_capture_target_fps
        };
        if publisher.presence.stream_viewers.is_empty() {
            interface.weak(tr!(no_viewers_yet));
            return;
        }
        egui::ScrollArea::both()
            .max_height(185.0)
            .show(interface, |interface| {
                egui::Grid::new(("viewer_stream_stats", publisher_id))
                    .striped(true)
                    .show(interface, |interface| {
                        for heading in [
                            tr!(viewer),
                            tr!(rtt_loss),
                            tr!(receive_rate),
                            tr!(frames_s),
                            tr!(delay),
                        ] {
                            interface.strong(heading);
                        }
                        interface.end_row();
                        for viewer_id in &publisher.presence.stream_viewers {
                            let viewer = self
                                .room
                                .members
                                .iter()
                                .find(|member| member.address.id == *viewer_id);
                            let is_self = viewer_id.to_string() == self.room.own_id;
                            interface
                                .label(viewer.map_or(tr!(unknown_viewer), |member| &member.name));
                            let report = if is_self {
                                self.room
                                    .last_presence
                                    .viewer_stream_samples
                                    .iter()
                                    .find(|sample| sample.publisher == publisher_id)
                            } else {
                                viewer
                                    .filter(|_| self.media_sample_is_current(*viewer_id))
                                    .and_then(|member| {
                                        member
                                            .presence
                                            .viewer_stream_samples
                                            .iter()
                                            .find(|sample| sample.publisher == publisher_id)
                                    })
                            };
                            if let Some(report) = report {
                                let rtt = report
                                    .rtt_ms
                                    .map_or_else(|| "—".into(), |rtt| tr!(ms_3, rtt = rtt));
                                let loss = report
                                    .outbound_loss_basis_points
                                    .filter(|loss| *loss <= 10_000)
                                    .map_or_else(
                                        || "—".into(),
                                        |loss| format!("{:.1}%", f64::from(loss) / 100.0),
                                    );
                                let route = match report.route {
                                    Some(Route::Direct) => tr!(direct),
                                    _ => tr!(route_unknown),
                                };
                                interface.label(format!("{rtt} / {loss}\n{route}"));
                                interface
                                    .label(tr!(mbps, f64::from(report.received_kbps) / 1_000.0));
                                interface.label(format!(
                                    "{} → {} → {}",
                                    report.received_fps, report.decoded_fps, report.presented_fps
                                ));
                                interface.vertical(|interface| {
                                    interface.label(bottleneck(source, target, report));
                                    draw_dropped_frames(interface, report.dropped);
                                });
                            } else {
                                interface.weak("—");
                                interface.weak("—");
                                interface.weak("—");
                                interface.weak(tr!(statistics_unavailable));
                            }
                            interface.end_row();
                        }
                    });
            });
        interface.small(tr!(
            packet_loss_from_viewer_to_source_received_decoded_displayed
        ));
    }
}

fn draw_dropped_frames(interface: &mut egui::Ui, drops: ViewerStreamDrops) {
    for (count, label) in [
        (drops.queue_full, tr!(queue_full)),
        (drops.late, tr!(expired_in_queue)),
        (drops.waiting_keyframe, tr!(waiting_for_keyframe)),
        (drops.decode_errors, tr!(decoding_errors)),
        (drops.before_present, tr!(replaced_before_display)),
    ] {
        if count > 0 {
            interface.small(format!("{label}: +{count}"));
        }
    }
}

fn bottleneck(
    source: Option<u64>,
    target: Option<u32>,
    sample: &ViewerStreamSample,
) -> &'static str {
    let noticeably_slower = |upstream: u64, downstream: u64| {
        upstream.saturating_sub(downstream) >= (upstream / 5).max(4)
    };
    let received = u64::from(sample.received_fps);
    let decoded = u64::from(sample.decoded_fps);
    let presented = u64::from(sample.presented_fps);
    if source.unwrap_or(0) == 0 && received == 0 {
        tr!(insufficient_data)
    } else if source.is_some_and(|fps| noticeably_slower(fps, received)) {
        tr!(receiving)
    } else if noticeably_slower(received, decoded) {
        tr!(decoding)
    } else if noticeably_slower(decoded, presented) {
        tr!(rendering)
    } else if source
        .zip(target)
        .is_some_and(|(fps, target)| noticeably_slower(u64::from(target), fps))
    {
        tr!(source)
    } else if source.is_none() {
        tr!(no_source_data)
    } else {
        "—"
    }
}

pub(super) fn summary_label(summary: VideoSummary) -> String {
    format!(
        "{}×{} · {} кадров/с · {:.1} Мбит/с",
        summary.width,
        summary.height,
        summary.frames_per_second,
        summary.bits_per_second as f64 / 1_000_000.0,
    )
}

fn bitrate_label(bits_per_second: Option<u64>) -> String {
    bits_per_second.map_or_else(
        || "—".into(),
        |bps| format!("{:.2} Мбит/с", bps as f64 / 1_000_000.0),
    )
}

pub(super) fn source_rates_label(
    target: Option<u64>,
    encoded: Option<u64>,
    frames: Option<u64>,
) -> String {
    format!(
        "У источника · Цель {} · Кодирует {} · {} кадров/с",
        bitrate_label(target),
        bitrate_label(encoded),
        frames.map_or_else(|| "—".into(), |value| value.to_string()),
    )
}

pub(super) fn viewer_label(
    statistics: &dyn VideoStatistics,
    source_target_bps: Option<u64>,
) -> String {
    let dropped = statistics.playback_drops();
    let skipped = dropped
        .queue_full
        .saturating_add(dropped.late)
        .saturating_add(dropped.waiting_keyframe);
    let target = bitrate_label(source_target_bps);
    format!(
        "{} · Цель источника {target}\nПропущено до декодирования: {skipped} · заменено до показа: {}",
        summary_label(statistics.summary()),
        dropped.before_present,
    )
}

pub(super) fn statistics_details(statistics: &dyn VideoStatistics, sending: bool) -> String {
    if sending {
        let details = statistics.source_details();
        let target = details.target_bps as f64 / 1_000_000.0;
        let adaptation = if details.bitrate_adjustment_unavailable {
            "\nАвтоподстройка битрейта недоступна."
        } else {
            ""
        };
        let encoder = details.encoder.as_deref().unwrap_or("ещё не запущен");
        return format!(
            "{}\nКодировщик: {encoder}\nЦель кодера на зрителя: {target:.2} Мбит/с{adaptation}\nКадров подготовлено: {}\nВ очередь передано: {} байт\nБитрейт одного видеопотока с заголовками Campfire; не суммарный uplink. Пропуски до кодировщика не измеряются.",
            summary_label(details.summary),
            details.frames,
            details.bytes,
        );
    }
    let details = statistics.playback_details();
    let summary = summary_label(details.summary);
    format!(
        "{summary}\nКадров/с · Получено {} · Декодировано {} · Отрисовано {}\nДекодировано кадров: {}\nПолучено: {} байт\nПропущено из-за заполненной очереди: {}\nУстарело в очереди: {}\nПропущено в ожидании ключевого кадра: {}\nОшибок декодирования: {}\nЗаменено до показа: {}",
        details.received_fps,
        details.decoded_fps,
        details.presented_fps,
        details.frames,
        details.bytes,
        details.dropped.queue_full,
        details.dropped.late,
        details.dropped.waiting_keyframe,
        details.dropped.decode_errors,
        details.dropped.before_present,
    )
}

pub(super) fn pressure_label(pressure: &StreamPressure) -> String {
    format!(
        "Счётчики у источника · Блокировки отправки {} · Рост задержки {} · Окна с потерями {}",
        pressure.blocked_writes, pressure.delay_samples, pressure.loss_samples,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_the_first_stage_with_a_meaningful_frame_rate_drop() {
        for (source, received, decoded, presented, label) in [
            (Some(0), 0, 0, 0, "Недостаточно данных"),
            (Some(26), 26, 26, 26, "Источник"),
            (Some(60), 37, 36, 35, "Получение"),
            (Some(60), 59, 34, 34, "Декодирование"),
            (Some(60), 59, 58, 25, "Отрисовка"),
            (Some(59), 58, 58, 56, "—"),
            (None, 60, 59, 58, "Нет данных источника"),
        ] {
            let sample = ViewerStreamSample {
                publisher: iroh::SecretKey::generate().public(),
                received_fps: received,
                decoded_fps: decoded,
                presented_fps: presented,
                received_kbps: 10_000,
                rtt_ms: None,
                outbound_loss_basis_points: None,
                route: None,
                dropped: ViewerStreamDrops::default(),
            };
            assert_eq!(bottleneck(source, Some(60), &sample), label);
        }
    }
}
