use super::Campfire;
use crate::networking::connection_status::Route;
use eframe::egui;
use std::time::{Duration, Instant};

impl Campfire {
    pub(super) fn draw_live_quality(&self, interface: &mut egui::Ui) {
        interface.collapsing(
            "Качество связи по участникам",
            |interface| {
                let now = Instant::now();
                let mut has_peers = false;
                for member in &self.room.members {
                    let id = member.address.id.to_string();
                    if id == self.room.own_id {
                        continue;
                    }
                    has_peers = true;
                    interface.add(
                        egui::Label::new(egui::RichText::new(&member.name).strong()).truncate(),
                    );
                    let link = self.room.connection_status.get(&id).filter(|link| {
                        now.saturating_duration_since(link.observed_at) <= Duration::from_secs(5)
                    });
                    let route = match link.map(|link| link.route) {
                        Some(Route::Direct) => "Напрямую",
                        Some(Route::Relay) => "Через relay",
                        _ => "Маршрут уточняется",
                    };
                    let delay = link.and_then(|link| link.round_trip).map_or_else(
                        || "—".into(),
                        |value| format!("{:.0} мс", value.as_secs_f64() * 1000.0),
                    );
                    let loss = link
                        .and_then(|link| link.transport_loss)
                        .map_or_else(|| "—".into(), |value| format!("{:.1}%", value.percent()));
                    interface.label(format!(
                        "{route} · Задержка {delay} · Исходящие потери {loss}"
                    ));
                    if member.presence.sharing {
                        interface.label(crate::media::video::StreamStatistics::source_rates_label(
                            member.presence.stream_target_bps,
                            member.presence.stream_encoded_bps,
                            member.presence.stream_encoded_fps,
                        ));
                    }
                    if let Some(pressure) = &member.presence.stream_pressure
                        && member.presence.sharing
                    {
                        interface.label(pressure.label());
                    }
                    if let Some(player) = self.players.get(&id) {
                        interface.label(player.stats.details(false));
                    }
                    interface.separator();
                }
                if !has_peers {
                    interface.label("Нет подключённых участников");
                }
            },
        );
    }
}
