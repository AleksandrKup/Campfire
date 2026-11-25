use super::Campfire;
use super::viewer_stream_stats::{pressure_label, source_rates_label, statistics_details};
use crate::localization::tr;
use crate::networking::connection_status::Route;
use crate::networking::room::VoiceLinkSample;
use eframe::egui;
use std::time::{Duration, Instant};

impl Campfire {
    pub(super) fn draw_live_quality(&self, interface: &mut egui::Ui) {
        interface.collapsing(tr!(connection_quality_by_member), |interface| {
            let now = Instant::now();
            if !self.room.last_presence.voice_link_samples.is_empty() {
                interface.strong(tr!(your_voice_connection));
                self.draw_voice_link_samples(
                    interface,
                    &self.room.last_presence.voice_link_samples,
                );
                interface.separator();
            }
            let mut has_peers = false;
            for member in &self.room.members {
                let id = member.address.id.to_string();
                if id == self.room.own_id {
                    continue;
                }
                has_peers = true;
                interface
                    .add(egui::Label::new(egui::RichText::new(&member.name).strong()).truncate());
                let link = self.room.connection_status.get(&id).filter(|link| {
                    now.saturating_duration_since(link.observed_at) <= Duration::from_secs(5)
                });
                let route = match link.map(|link| link.route) {
                    Some(Route::Direct) => tr!(direct),
                    _ => tr!(detecting_route),
                };
                let delay = link.and_then(|link| link.round_trip).map_or_else(
                    || "—".into(),
                    |value| tr!(ms_4, value.as_secs_f64() * 1000.0),
                );
                let loss = link
                    .and_then(|link| link.transport_loss)
                    .map_or_else(|| "—".into(), |value| format!("{:.1}%", value.percent()));
                interface.label(tr!(
                    latency_outgoing_loss,
                    route = route,
                    delay = delay,
                    loss = loss
                ));
                if member.presence.sharing {
                    interface.label(source_rates_label(
                        member.presence.stream_target_bps,
                        member.presence.stream_encoded_bps,
                        member.presence.stream_encoded_fps,
                    ));
                }
                if let Some(pressure) = &member.presence.stream_pressure
                    && member.presence.sharing
                {
                    interface.label(pressure_label(pressure));
                }
                if let Some(player) = self.playback.source(&id) {
                    interface.label(statistics_details(player.statistics(), false));
                }
                if self.media_sample_is_current(member.address.id)
                    && !member.presence.voice_link_samples.is_empty()
                {
                    interface.weak(tr!(voice_reception_for_this_member));
                    self.draw_voice_link_samples(interface, &member.presence.voice_link_samples);
                }
                interface.separator();
            }
            if !has_peers {
                interface.label(tr!(no_connected_members));
            }
        });
    }

    fn draw_voice_link_samples(&self, interface: &mut egui::Ui, links: &[VoiceLinkSample]) {
        for link in links {
            let Some(speaker) = self
                .room
                .members
                .iter()
                .find(|member| member.address.id == link.speaker)
            else {
                continue;
            };
            let playout = link.playout;
            let rtt = link
                .rtt_ms
                .map_or_else(|| "—".into(), |value| tr!(ms_5, value = value));
            interface.label(tr!(
                rtt_jitter_ms_buffer_ms_queued_ms_target,
                speaker.name,
                playout.jitter_ms,
                playout.queued_ms,
                playout.target_buffer_ms,
                rtt = rtt
            ));
            interface.small(tr!(
                current_voice_stream_late_frames_recovered_dropped_from_queue,
                playout.late_packets,
                playout.concealed_frames,
                playout.trimmed_packets,
            ));
        }
    }
}
