pub use crate::networking::connection_status::{ConnectionStatus, Route};
use eframe::egui::{self, RichText};
use std::time::{Duration, Instant};
impl ConnectionStatus {
    fn label(self, now: Instant) -> String {
        if now.saturating_duration_since(self.observed_at) > Duration::from_secs(3) {
            return "Обновляем маршрут…".into();
        }
        let route = match self.route {
            Route::Direct => "Напрямую",
            Route::Relay => "Через ретранслятор",
            Route::Unknown => return "Определяем маршрут…".into(),
        };
        match self.round_trip {
            Some(duration) if duration < Duration::from_millis(1) => format!("{route} · <1 мс"),
            Some(duration) => format!("{route} · {} мс", duration.as_millis()),
            None => route.into(),
        }
    }
}

pub fn show(interface: &mut egui::Ui, status: Option<ConnectionStatus>) {
    let label = status
        .map(|status| status.label(Instant::now()))
        .unwrap_or_else(|| "Определяем маршрут…".into());
    interface
        .label(RichText::new(label).size(10.0).color(crate::ui::theme::MUTED))
        .on_hover_text(
            "Текущий путь соединения с этим участником. Время в миллисекундах — путь пакета туда и обратно (RTT). К задержке голоса также добавляются захват и буфер воспроизведения.",
        );
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stale_route_and_submillisecond_measurement_are_not_misleading() {
        let now = Instant::now();
        let status = ConnectionStatus {
            route: Route::Direct,
            round_trip: Some(Duration::from_micros(100)),
            observed_at: now,
        };
        assert_eq!(status.label(now), "Напрямую · <1 мс");
        assert_eq!(
            status.label(now + Duration::from_secs(4)),
            "Обновляем маршрут…"
        );
        assert_eq!(
            ConnectionStatus {
                route: Route::Relay,
                round_trip: Some(Duration::from_millis(83)),
                observed_at: now,
            }
            .label(now),
            "Через ретранслятор · 83 мс"
        );
        assert_eq!(
            ConnectionStatus {
                route: Route::Unknown,
                round_trip: Some(Duration::from_millis(83)),
                observed_at: now,
            }
            .label(now),
            "Определяем маршрут…"
        );
    }
}
