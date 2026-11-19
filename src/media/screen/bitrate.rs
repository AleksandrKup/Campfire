use crate::media::video::{StreamStatistics, VideoEncoder};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

const SAMPLE_PERIOD: Duration = Duration::from_secs(1);
const CONGESTED_SAMPLES: u8 = 2;
const CLEAR_SAMPLES: u8 = 5;
const MINIMUM_MEGABITS_PER_SECOND: u32 = 1;

pub(super) struct AdaptiveBitrate {
    maximum_megabits_per_second: u32,
    pub(super) target_megabits_per_second: u32,
    last_sample: Instant,
    last_pressure_total: u64,
    congested_samples: u8,
    clear_samples: u8,
    can_adjust: bool,
}

impl AdaptiveBitrate {
    pub(super) fn new(maximum: u32, now: Instant, pressure_total: u64) -> Self {
        Self {
            maximum_megabits_per_second: maximum,
            target_megabits_per_second: maximum,
            last_sample: now,
            last_pressure_total: pressure_total,
            congested_samples: 0,
            clear_samples: 0,
            can_adjust: true,
        }
    }

    pub(super) fn adjust_encoder(
        &mut self,
        encoder: &mut VideoEncoder,
        statistics: &StreamStatistics,
        pressure_total: u64,
    ) {
        if !self.can_adjust {
            return;
        }
        let Some(target) = self.sample(Instant::now(), pressure_total) else {
            return;
        };
        if let Err(error) = encoder.set_bitrate(target) {
            eprintln!("live video bitrate: {error:#}");
            self.can_adjust = false;
            statistics
                .bitrate_adjustment_unavailable
                .store(true, Ordering::Relaxed);
            return;
        }
        self.target_megabits_per_second = target;
        statistics
            .target_megabits_per_second
            .store(target.into(), Ordering::Relaxed);
    }

    fn sample(&mut self, now: Instant, pressure_total: u64) -> Option<u32> {
        let elapsed = now.saturating_duration_since(self.last_sample);
        if elapsed < SAMPLE_PERIOD {
            return None;
        }
        if elapsed >= SAMPLE_PERIOD * 2 {
            self.congested_samples = 0;
            self.clear_samples = 0;
        }
        let congested = pressure_total != self.last_pressure_total;
        self.last_sample = now;
        self.last_pressure_total = pressure_total;
        let current = self.target_megabits_per_second;
        let suggested = if congested {
            self.clear_samples = 0;
            self.congested_samples += 1;
            if self.congested_samples < CONGESTED_SAMPLES {
                return None;
            }
            self.congested_samples = 0;
            (current * 3 / 4).max(MINIMUM_MEGABITS_PER_SECOND)
        } else {
            self.congested_samples = 0;
            self.clear_samples += 1;
            if self.clear_samples < CLEAR_SAMPLES {
                return None;
            }
            self.clear_samples = 0;
            let recovery_step = self.maximum_megabits_per_second.div_ceil(10);
            (current + recovery_step).min(self.maximum_megabits_per_second)
        };
        (suggested != current).then_some(suggested)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn consecutive_pressure_reduces_rate_and_recovery_requires_five_clear_samples() {
        let start = Instant::now();
        let mut adaptive = AdaptiveBitrate::new(40, start, 10);
        let sample_at = |second| start + Duration::from_secs(second);
        assert_eq!(adaptive.sample(sample_at(1), 11), None);
        assert_eq!(adaptive.sample(sample_at(2), 11), None);
        assert_eq!(adaptive.sample(sample_at(3), 12), None);
        assert_eq!(adaptive.sample(sample_at(4), 13), Some(30));
        adaptive.target_megabits_per_second = 30;
        for second in 5..9 {
            assert_eq!(adaptive.sample(sample_at(second), 13), None);
        }
        assert_eq!(adaptive.sample(sample_at(9), 13), Some(34));
        adaptive.target_megabits_per_second = 38;
        for second in 10..14 {
            assert_eq!(adaptive.sample(sample_at(second), 13), None);
        }
        assert_eq!(adaptive.sample(sample_at(14), 13), Some(40));
    }

    #[test]
    fn sample_gaps_break_congestion_streaks_and_persistent_pressure_has_a_floor() {
        let start = Instant::now();
        let mut adaptive = AdaptiveBitrate::new(5, start, 0);
        let sample_at = |second| start + Duration::from_secs(second);
        assert_eq!(adaptive.sample(sample_at(1), 1), None);
        assert_eq!(adaptive.sample(sample_at(4), 5), None);
        assert_eq!(adaptive.sample(sample_at(5), 6), Some(3));
        adaptive.target_megabits_per_second = 2;
        assert_eq!(adaptive.sample(sample_at(6), 7), None);
        assert_eq!(adaptive.sample(sample_at(7), 8), Some(1));
        adaptive.target_megabits_per_second = 1;
        assert_eq!(adaptive.sample(sample_at(8), 9), None);
        assert_eq!(adaptive.sample(sample_at(9), 10), None);
    }
}
