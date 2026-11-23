use std::time::{Duration, Instant};
mod loss;
#[cfg(test)]
mod relay_cadence;
use loss::LossWindow;
pub use loss::TransportLoss;
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Route {
    Direct,
    Relay,
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Copy, Debug)]
pub struct ConnectionStatus {
    pub route: Route,
    pub round_trip: Option<Duration>,
    pub transport_loss: Option<TransportLoss>,
    pub observed_at: Instant,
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
            transport_loss: None,
            observed_at: Instant::now(),
        }
    }
}

#[derive(Default)]
pub(crate) struct ConnectionSampler {
    identity: Option<(usize, iroh::endpoint::PathId)>,
    loss: LossWindow,
}

impl ConnectionSampler {
    pub(crate) fn sample(&mut self, connection: &iroh::endpoint::Connection) -> ConnectionStatus {
        let mut status = ConnectionStatus::sample(connection);
        let paths = connection.paths();
        let identity = paths
            .iter()
            .find(|path| path.is_selected())
            .map(|path| (connection.stable_id(), path.id()));
        self.reset_if_changed(identity);
        if identity.is_some() {
            let statistics = connection.stats();
            status.transport_loss = self.loss.observe(
                status.observed_at,
                statistics.sent_packets,
                statistics.lost_packets,
            );
        }
        status
    }

    fn reset_if_changed(&mut self, identity: Option<(usize, iroh::endpoint::PathId)>) {
        if identity != self.identity || identity.is_none() {
            self.identity = identity;
            self.loss = LossWindow::default();
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn real_loopback_traffic_populates_transport_statistics() -> anyhow::Result<()> {
        use crate::networking::room::loopback_endpoint_builder;
        use anyhow::{Context, ensure};
        const PROTOCOL: &[u8] = b"campfire/quality-test/1";
        let host = loopback_endpoint_builder()?
            .alpns(vec![PROTOCOL.to_vec()])
            .bind()
            .await?;
        let guest = loopback_endpoint_builder()?.bind().await?;
        let result = tokio::time::timeout(Duration::from_secs(12), async {
            let accepting = async {
                host.accept()
                    .await
                    .context("Test host closed")?
                    .await
                    .map_err(anyhow::Error::from)
            };
            let (accepted, connected) =
                tokio::join!(accepting, guest.connect(host.addr(), PROTOCOL));
            let accepted = accepted?;
            let connected = connected?;
            let mut sampler = ConnectionSampler::default();
            assert!(sampler.sample(&connected).transport_loss.is_none());
            for packet in 0..300 {
                connected.send_datagram(bytes::Bytes::from_static(
                    b"synthetic transport quality probe",
                ))?;
                let received = accepted.read_datagram().await?;
                ensure!(
                    &received[..] == b"synthetic transport quality probe",
                    "Unexpected test packet"
                );
                tokio::time::sleep(Duration::from_millis(20)).await;
                if packet % 50 == 49 {
                    let status = sampler.sample(&connected);
                    ensure!(status.route == Route::Direct, "Expected loopback route");
                    ensure!(status.round_trip.is_some(), "Missing RTT");
                    if let Some(loss) = status.transport_loss {
                        ensure!(
                            loss.sent_packets >= 50 && loss.span >= Duration::from_secs(3),
                            "Insufficient traffic window"
                        );
                        ensure!(
                            (0.0..=100.0).contains(&loss.percent()),
                            "Invalid transport loss estimate"
                        );
                        return Ok::<(), anyhow::Error>(());
                    }
                }
            }
            anyhow::bail!("Transport estimate did not become available")
        })
        .await;
        tokio::join!(host.close(), guest.close());
        result.context("Loopback quality test timed out")?
    }

    #[test]
    fn replacing_connection_or_selected_path_discards_old_loss_samples() {
        let mut sampler = ConnectionSampler::default();
        let first = Some((1, 0_u32.into()));
        sampler.reset_if_changed(first);
        let now = Instant::now();
        assert!(sampler.loss.observe(now, 100, 0).is_none());
        for second in 1..=3 {
            sampler
                .loss
                .observe(now + Duration::from_secs(second), 100 + second * 50, 2);
        }
        sampler.reset_if_changed(first);
        assert!(
            sampler
                .loss
                .observe(now + Duration::from_secs(4), 300, 2)
                .is_some()
        );
        for identity in [Some((2, 0_u32.into())), Some((2, 1_u32.into())), None] {
            sampler.reset_if_changed(identity);
            assert!(
                sampler
                    .loss
                    .observe(now + Duration::from_secs(5), 350, 2)
                    .is_none()
            );
        }
    }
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
}
