use eframe::egui::{self, RichText};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Route {
    Direct,
    Relay,
    Unknown,
}

#[derive(Clone, Copy, Debug)]
pub struct ConnectionStatus {
    pub route: Route,
    pub round_trip: Option<Duration>,
    observed_at: Instant,
}

impl ConnectionStatus {
    pub fn sample(connection: &iroh::endpoint::Connection) -> Self {
        let paths = connection.paths();
        let selected = paths.iter().find(|path| path.is_selected());
        Self {
            route: match &selected {
                Some(path) if path.is_ip() => Route::Direct,
                Some(path) if path.is_relay() => Route::Relay,
                _ => Route::Unknown,
            },
            round_trip: selected.map(|path| path.rtt()),
            observed_at: Instant::now(),
        }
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

pub fn show(interface: &mut egui::Ui, status: Option<ConnectionStatus>) {
    let label = status
        .map(|status| status.label(Instant::now()))
        .unwrap_or_else(|| "Определяем маршрут…".into());
    interface
        .label(RichText::new(label).size(10.0).color(crate::ui_bits::MUTED))
        .on_hover_text(
            "Текущий путь соединения с этим участником. Время в миллисекундах — путь пакета туда и обратно (RTT). К задержке голоса также добавляются захват и буфер воспроизведения.",
        );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    #[ignore = "Requires a reachable relay; uses two synthetic endpoints on this PC"]
    async fn selected_relay_path_is_reported_when_ip_is_disabled() -> anyhow::Result<()> {
        use anyhow::Context;
        use iroh::{Endpoint, endpoint::presets};

        const PROTOCOL: &[u8] = b"campfire/route-test/1";
        let host = Endpoint::builder(presets::N0)
            .clear_ip_transports()
            .alpns(vec![PROTOCOL.to_vec()])
            .bind()
            .await?;
        let guest = Endpoint::builder(presets::N0)
            .clear_ip_transports()
            .bind()
            .await?;
        let result = tokio::time::timeout(Duration::from_secs(20), async {
            tokio::join!(host.online(), guest.online());
            let accepting = async {
                host.accept()
                    .await
                    .context("Relay host closed")?
                    .await
                    .map_err(anyhow::Error::from)
            };
            let (accepted, connected) =
                tokio::join!(accepting, guest.connect(host.addr(), PROTOCOL));
            let accepted = accepted?;
            let connected = connected?;
            for connection in [&accepted, &connected] {
                let status = ConnectionStatus::sample(connection);
                anyhow::ensure!(
                    status.route == Route::Relay,
                    "Selected path was not a relay"
                );
                anyhow::ensure!(
                    status.round_trip.is_some(),
                    "Selected path has no RTT estimate"
                );
            }
            Ok::<(), anyhow::Error>(())
        })
        .await;
        host.close().await;
        guest.close().await;
        result.context("Synthetic relay connection timed out")?
    }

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
