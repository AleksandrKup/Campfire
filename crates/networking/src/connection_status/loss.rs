use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

const WINDOW: Duration = Duration::from_secs(10);
const MAX_SAMPLE_GAP: Duration = Duration::from_secs(2);
const MINIMUM_SPAN: Duration = Duration::from_secs(3);
const MINIMUM_PACKETS: u64 = 50;

/// Outgoing QUIC transport statistics, including ACKs and retransmissions.
/// Loss detection is delayed, so this is a recent estimate, not voice loss.
#[derive(Clone, Copy, Debug)]
pub struct TransportLoss {
    pub sent_packets: u64,
    pub lost_packets: u64,
    pub span: Duration,
}

impl TransportLoss {
    pub fn percent(self) -> f64 {
        if self.sent_packets == 0 {
            return 0.0;
        }
        (self.lost_packets as f64 / self.sent_packets as f64 * 100.0).min(100.0)
    }
}

#[derive(Clone, Copy)]
struct Sample {
    at: Instant,
    sent: u64,
    lost: u64,
}

#[derive(Default)]
pub(super) struct LossWindow {
    samples: VecDeque<Sample>,
}

impl LossWindow {
    pub(super) fn observe(&mut self, now: Instant, sent: u64, lost: u64) -> Option<TransportLoss> {
        let previous = self.samples.back().copied();
        if previous.is_some_and(|previous| {
            now <= previous.at
                || now.saturating_duration_since(previous.at) > MAX_SAMPLE_GAP
                || sent <= previous.sent
                || lost < previous.lost
        }) {
            self.samples.clear();
        }
        self.samples.push_back(Sample {
            at: now,
            sent,
            lost,
        });
        while self
            .samples
            .front()
            .is_some_and(|first| now.saturating_duration_since(first.at) > WINDOW)
        {
            self.samples.pop_front();
        }
        let first = self.samples.front()?;
        let span = now.saturating_duration_since(first.at);
        let sent_packets = sent.checked_sub(first.sent)?;
        if span < MINIMUM_SPAN
            || sent_packets < MINIMUM_PACKETS
            || previous.is_none_or(|previous| sent <= previous.sent)
        {
            return None;
        }
        Some(TransportLoss {
            sent_packets,
            lost_packets: lost.checked_sub(first.lost)?,
            span,
        })
    }
}

#[cfg(feature = "test-support")]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn traffic_window_expires_old_loss_and_idle_is_not_zero_percent() {
        let mut window = LossWindow::default();
        let now = Instant::now();
        for second in 0..=2 {
            assert!(
                window
                    .observe(now + Duration::from_secs(second), second * 20, 2)
                    .is_none()
            );
        }
        let loss = window.observe(now + Duration::from_secs(3), 60, 5).unwrap();
        assert_eq!(loss.sent_packets, 60);
        assert_eq!(loss.lost_packets, 3);
        assert_eq!(loss.percent(), 5.0);
        assert_eq!(loss.span, Duration::from_secs(3));
        for second in 4..=14 {
            let loss = window
                .observe(now + Duration::from_secs(second), second * 20, 5)
                .unwrap();
            assert!(loss.span <= WINDOW);
            if second == 14 {
                assert_eq!(loss.percent(), 0.0);
            }
        }
        assert!(
            window
                .observe(now + Duration::from_secs(15), 280, 5)
                .is_none()
        );
        assert!(
            window
                .observe(now + Duration::from_secs(18), 340, 5)
                .is_none()
        );
    }

    pub(crate) fn sparse_traffic_counter_resets_and_delayed_loss_never_produce_invalid_rates() {
        let now = Instant::now();
        let mut window = LossWindow::default();
        for second in 0..=12 {
            assert!(
                window
                    .observe(now + Duration::from_secs(second), second, 0)
                    .is_none()
            );
        }
        assert!(
            window
                .observe(now + Duration::from_secs(13), 100, 5)
                .is_some()
        );
        assert!(
            window
                .observe(now + Duration::from_secs(14), 0, 0)
                .is_none()
        );
        for second in 15..=17 {
            window.observe(now + Duration::from_secs(second), (second - 14) * 20, 1_000);
        }
        let loss = window
            .observe(now + Duration::from_secs(18), 80, 1_000)
            .unwrap();
        assert_eq!(loss.percent(), 100.0);
        assert!(
            window
                .observe(now + Duration::from_secs(19), 100, 0)
                .is_none()
        );
        assert!(
            window
                .observe(now + Duration::from_secs(19), 120, 0)
                .is_none()
        );
        assert_eq!(window.samples.len(), 1);
    }
}
