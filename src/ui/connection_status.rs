use crate::networking::connection_status::{ConnectionStatus, Route};
use eframe::egui::{self, RichText};
use std::time::{Duration, Instant};
impl ConnectionStatus {
    fn is_current(self, now: Instant) -> bool {
        self.route != Route::Unknown
            && now.saturating_duration_since(self.observed_at) <= Duration::from_secs(3)
    }

    fn quality(self, now: Instant) -> Option<Quality> {
        if !self.is_current(now) {
            return None;
        }
        let latency = self.round_trip?;
        let loss = self.transport_loss?.percent();
        Some(if latency >= Duration::from_millis(300) || loss >= 5.0 {
            Quality::Poor
        } else if latency >= Duration::from_millis(150) || loss >= 1.0 {
            Quality::Fair
        } else {
            Quality::Good
        })
    }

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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Quality {
    Good,
    Fair,
    Poor,
}

impl Quality {
    fn appearance(self) -> (&'static str, egui::Color32) {
        match self {
            Self::Good => ("Хорошее", crate::ui::theme::success_color()),
            Self::Fair => ("Среднее", crate::ui::theme::accent_color()),
            Self::Poor => ("Плохое", crate::ui::theme::danger_color()),
        }
    }
}

pub fn show(interface: &mut egui::Ui, status: Option<ConnectionStatus>) {
    let now = Instant::now();
    let label = status
        .map(|status| status.label(now))
        .unwrap_or_else(|| "Определяем маршрут…".into());
    interface
        .label(RichText::new(label).size(10.0).color(crate::ui::theme::muted_text_color()))
        .on_hover_text(
            "Текущий путь соединения с этим участником. Время в миллисекундах — путь пакета туда и обратно (RTT). К задержке голоса также добавляются захват и буфер воспроизведения.",
        );
    let Some(status) = status.filter(|status| status.is_current(now)) else {
        return;
    };
    if let Some(quality) = status.quality(now) {
        let (name, color) = quality.appearance();
        let loss = status
            .transport_loss
            .expect("Quality requires measured loss");
        interface.label(RichText::new(format!("{name} · потери ≈{:.1}%", loss.percent())).size(10.0).color(color))
            .on_hover_text(format!(
                "Оценка исходящего QUIC-соединения за {:.0} с: отправлено {} пакетов, объявлено потерянными {}. Включены служебные пакеты и повторные передачи на всех путях. Обнаружение потерь запаздывает, процент приблизительный.\nХорошее: RTT <150 мс и потери <1%; среднее: до 300 мс и 5%; иначе плохое. Это ориентир сети, а не измерение качества звука, потерь входящего голоса или задержки до уха.",
                loss.span.as_secs_f64(), loss.sent_packets, loss.lost_packets));
    } else {
        interface.label(RichText::new("Качество: мало данных").size(10.0).color(crate::ui::theme::muted_text_color()))
            .on_hover_text("Для оценки нужны минимум 3 секунды и 50 исходящих QUIC-пакетов за последние 10 секунд. При паузе в отправке, смене пути или переподключении оценка сбрасывается. Дополнительные проверочные пакеты не отправляются.");
    }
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
            transport_loss: None,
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
                transport_loss: None,
                observed_at: now,
            }
            .label(now),
            "Через ретранслятор · 83 мс"
        );
        assert_eq!(
            ConnectionStatus {
                route: Route::Unknown,
                round_trip: Some(Duration::from_millis(83)),
                transport_loss: None,
                observed_at: now,
            }
            .label(now),
            "Определяем маршрут…"
        );
    }

    #[test]
    fn quality_requires_recent_measurements_and_uses_both_loss_and_latency() {
        let now = Instant::now();
        let mut status = ConnectionStatus {
            route: Route::Direct,
            round_trip: Some(Duration::from_millis(20)),
            transport_loss: None,
            observed_at: now,
        };
        assert_eq!(status.quality(now), None);
        for (latency, lost, expected) in [
            (149, 0, Quality::Good),
            (150, 0, Quality::Fair),
            (299, 4, Quality::Fair),
            (300, 0, Quality::Poor),
            (20, 1, Quality::Fair),
            (20, 5, Quality::Poor),
        ] {
            status.round_trip = Some(Duration::from_millis(latency));
            status.transport_loss = Some(crate::networking::connection_status::TransportLoss {
                sent_packets: 100,
                lost_packets: lost,
                span: Duration::from_secs(5),
            });
            assert_eq!(status.quality(now), Some(expected));
        }
        assert_eq!(status.quality(now + Duration::from_secs(4)), None);
        status.route = Route::Unknown;
        assert_eq!(status.quality(now), None);
        status.route = Route::Relay;
        status.round_trip = None;
        assert_eq!(status.quality(now), None);
    }
}
