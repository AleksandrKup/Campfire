use std::{
    sync::atomic::{AtomicU64, AtomicUsize, Ordering},
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Default)]
pub(crate) struct VideoEgressFeedback {
    pub(crate) viewers: usize,
    pub(crate) blocked_writes: u64,
    pub(crate) delay_samples: u64,
}

#[derive(Default)]
pub(crate) struct VideoSendPressure {
    viewers: AtomicUsize,
    blocked_writes: AtomicU64,
    delay_samples: AtomicU64,
}

impl VideoSendPressure {
    pub(crate) fn set_viewers(&self, viewers: usize) {
        self.viewers.store(viewers, Ordering::Relaxed);
    }

    pub(crate) fn feedback(&self) -> VideoEgressFeedback {
        VideoEgressFeedback {
            viewers: self.viewers.load(Ordering::Relaxed),
            blocked_writes: self.blocked_writes.load(Ordering::Relaxed),
            delay_samples: self.delay_samples.load(Ordering::Relaxed),
        }
    }

    pub(super) fn record(&self) {
        self.blocked_writes.fetch_add(1, Ordering::Relaxed);
    }

    pub(super) fn record_delay(&self) {
        self.delay_samples.fetch_add(1, Ordering::Relaxed);
    }
}

const RTT_SAMPLE_PERIOD: Duration = Duration::from_millis(125);
const RTT_BASELINE_IDLE: Duration = Duration::from_secs(2);
const QUEUE_DELAY_THRESHOLD: Duration = Duration::from_millis(12);

#[derive(Default)]
pub(super) struct VideoPathDelay {
    previous_sample: Option<(Instant, Duration)>,
}

impl VideoPathDelay {
    pub(super) fn needs_sample(&self, now: Instant) -> bool {
        self.previous_sample
            .is_none_or(|(sampled, _)| now.saturating_duration_since(sampled) >= RTT_SAMPLE_PERIOD)
    }

    pub(super) fn observe(&mut self, now: Instant, round_trip: Duration) -> bool {
        let baseline = self
            .previous_sample
            .filter(|(sampled, _)| now.saturating_duration_since(*sampled) < RTT_BASELINE_IDLE)
            .map_or(round_trip, |(_, minimum)| minimum.min(round_trip));
        self.previous_sample = Some((now, baseline));
        let threshold = QUEUE_DELAY_THRESHOLD.max(baseline / 5);
        round_trip.saturating_sub(baseline) >= threshold
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rising_rtt_reports_queue_pressure_without_waiting_for_a_blocked_write() {
        let now = Instant::now();
        let ms = Duration::from_millis;
        let mut delay = VideoPathDelay::default();
        assert!(delay.needs_sample(now));
        assert!(!delay.observe(now, ms(35)));
        assert!(!delay.needs_sample(now + ms(124)));
        assert!(delay.needs_sample(now + ms(125)));
        assert!(!delay.observe(now + ms(125), ms(46)));
        assert!(delay.observe(now + ms(250), ms(47)));
        assert!(!delay.observe(now + ms(2700), ms(125)));
        assert!(!delay.observe(now + ms(3000), ms(149)));
        assert!(delay.observe(now + ms(3250), ms(150)));
    }
}
