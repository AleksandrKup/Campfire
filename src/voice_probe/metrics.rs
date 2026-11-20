use crate::networking::{connection_status::Route, room::Event};
use std::{
    sync::mpsc::Receiver,
    time::{Duration, Instant},
};

pub(super) fn milliseconds(value: Duration) -> f64 {
    value.as_secs_f64() * 1000.0
}

#[derive(Default)]
pub(super) struct PacketArrivals {
    first: Option<Instant>,
    latest: Option<Instant>,
    largest_gap: Option<Duration>,
}

impl PacketArrivals {
    pub(super) fn observe(&mut self, received_at: Instant) {
        self.first.get_or_insert(received_at);
        if let Some(previous) = self.latest.replace(received_at) {
            let gap = received_at.saturating_duration_since(previous);
            self.largest_gap = Some(self.largest_gap.unwrap_or_default().max(gap));
        }
    }

    pub(super) fn first_since(&self, origin: Instant) -> Option<f64> {
        self.first
            .map(|first| milliseconds(first.saturating_duration_since(origin)))
    }

    pub(super) fn span(&self) -> Option<f64> {
        Some(milliseconds(
            self.latest?.saturating_duration_since(self.first?),
        ))
    }

    pub(super) fn largest_gap(&self) -> Option<f64> {
        self.largest_gap.map(milliseconds)
    }
}

#[derive(serde::Serialize)]
pub(super) struct QuicSample {
    since_peer_ms: f64,
    route: &'static str,
    rtt_ms: Option<f64>,
    lost_packets: Option<u64>,
    sent_packets: Option<u64>,
}

pub(super) fn quic_samples(
    events: &Receiver<Event>,
    peer: &str,
    origin: Instant,
) -> Vec<QuicSample> {
    events
        .try_iter()
        .filter_map(|event| {
            let Event::ConnectionStatus(statuses) = event else {
                return None;
            };
            let status = statuses.get(peer)?;
            let elapsed = status.observed_at.checked_duration_since(origin)?;
            let route = match status.route {
                Route::Direct => "direct",
                Route::Relay => "relay",
                Route::Unknown => "unknown",
            };
            Some(QuicSample {
                since_peer_ms: milliseconds(elapsed),
                route,
                rtt_ms: status.round_trip.map(milliseconds),
                lost_packets: status.transport_loss.map(|loss| loss.lost_packets),
                sent_packets: status.transport_loss.map(|loss| loss.sent_packets),
            })
        })
        .collect()
}
