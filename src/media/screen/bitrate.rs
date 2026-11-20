use crate::media::{
    video::{StreamStatistics, VideoEncoder},
    video_wire::VideoEgressFeedback,
};
use std::{
    sync::atomic::Ordering,
    time::{Duration, Instant},
};

#[cfg(test)]
mod fixture;

const SAMPLE_PERIOD: Duration = Duration::from_millis(250);
const REDUCTION_INTERVAL: Duration = Duration::from_secs(1);
const CLEAR_SAMPLES: u8 = 20;
const STARTUP_CLEAR_SAMPLES: u8 = 4;
const MINIMUM_BITS_PER_SECOND: u64 = 1_000_000;
const STARTUP_BITS_PER_SECOND: u64 = 2_500_000;

pub(super) struct AdaptiveBitrate {
    maximum_bits_per_second: u64,
    total_bits_per_second: u64,
    encoder_bits_per_second: u64,
    last_sample: Instant,
    last_reduction: Option<Instant>,
    last_feedback: VideoEgressFeedback,
    blocked_samples: u8,
    clear_samples: u8,
    probing_capacity: bool,
    can_adjust: bool,
}

impl AdaptiveBitrate {
    pub(super) fn new(maximum_megabits: u32, now: Instant, feedback: VideoEgressFeedback) -> Self {
        let maximum_bits_per_second = u64::from(maximum_megabits.max(1)) * 1_000_000;
        Self {
            maximum_bits_per_second,
            total_bits_per_second: maximum_bits_per_second.min(STARTUP_BITS_PER_SECOND),
            encoder_bits_per_second: 0,
            last_sample: now,
            last_reduction: None,
            last_feedback: feedback,
            blocked_samples: 0,
            clear_samples: 0,
            probing_capacity: true,
            can_adjust: true,
        }
    }

    pub(super) fn reset_samples(&mut self, now: Instant, feedback: VideoEgressFeedback) {
        self.last_sample = now;
        self.last_feedback = feedback;
        self.blocked_samples = 0;
        self.clear_samples = 0;
    }

    pub(super) fn prepare_encoder(
        &mut self,
        statistics: &StreamStatistics,
        feedback: VideoEgressFeedback,
    ) -> u64 {
        let target = self.update_target(Instant::now(), feedback);
        self.can_adjust = true;
        statistics
            .bitrate_adjustment_unavailable
            .store(false, Ordering::Relaxed);
        self.record_encoder_bitrate(statistics, target);
        target
    }

    pub(super) fn adjust_encoder(
        &mut self,
        encoder: &mut VideoEncoder,
        statistics: &StreamStatistics,
        feedback: VideoEgressFeedback,
    ) {
        if !self.can_adjust {
            return;
        }
        let target = self.update_target(Instant::now(), feedback);
        if target == self.encoder_bits_per_second {
            return;
        }
        if let Err(error) = encoder.set_bitrate(target) {
            eprintln!("live video bitrate: {error:#}");
            self.can_adjust = false;
            statistics
                .bitrate_adjustment_unavailable
                .store(true, Ordering::Relaxed);
            return;
        }
        self.record_encoder_bitrate(statistics, target);
    }

    fn record_encoder_bitrate(&mut self, statistics: &StreamStatistics, target: u64) {
        self.encoder_bits_per_second = target;
        statistics
            .target_bits_per_second
            .store(target, Ordering::Relaxed);
    }

    fn update_target(&mut self, now: Instant, feedback: VideoEgressFeedback) -> u64 {
        if feedback.viewers == 0 {
            self.total_bits_per_second = self.maximum_bits_per_second.min(STARTUP_BITS_PER_SECOND);
            self.probing_capacity = true;
            self.last_reduction = None;
            self.reset_samples(now, feedback);
            return self.maximum_bits_per_second;
        }
        if now.saturating_duration_since(self.last_sample) >= SAMPLE_PERIOD {
            self.update_budget(now, feedback);
        }
        (self.total_bits_per_second / feedback.viewers as u64).max(1)
    }

    fn update_budget(&mut self, now: Instant, feedback: VideoEgressFeedback) {
        if now.saturating_duration_since(self.last_sample) >= Duration::from_secs(2) {
            self.blocked_samples = 0;
            self.clear_samples = 0;
        }
        let delayed = feedback.delay_samples != self.last_feedback.delay_samples;
        let blocked = feedback.blocked_writes != self.last_feedback.blocked_writes;
        self.last_sample = now;
        self.last_feedback = feedback;

        if delayed || blocked {
            self.clear_samples = 0;
            self.blocked_samples = if blocked { self.blocked_samples + 1 } else { 0 };
            if (delayed || self.blocked_samples >= 2)
                && self.last_reduction.is_none_or(|previous| {
                    now.saturating_duration_since(previous) >= REDUCTION_INTERVAL
                })
            {
                self.blocked_samples = 0;
                self.probing_capacity = false;
                self.last_reduction = Some(now);
                let reduced = if delayed {
                    self.total_bits_per_second * 2 / 3
                } else {
                    self.total_bits_per_second * 3 / 4
                };
                self.total_bits_per_second = reduced.max(MINIMUM_BITS_PER_SECOND);
            }
        } else {
            self.blocked_samples = 0;
            self.clear_samples += 1;
            let clear_samples_needed = if self.probing_capacity {
                STARTUP_CLEAR_SAMPLES
            } else {
                CLEAR_SAMPLES
            };
            if self.clear_samples == clear_samples_needed {
                self.clear_samples = 0;
                let recovery = if self.probing_capacity {
                    self.total_bits_per_second / 4
                } else {
                    self.total_bits_per_second.div_ceil(10).min(1_000_000)
                };
                self.total_bits_per_second =
                    (self.total_bits_per_second + recovery).min(self.maximum_bits_per_second);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn viewer_changes_apply_immediately_even_below_one_megabit_per_viewer() {
        let now = Instant::now();
        let mut feedback = VideoEgressFeedback::default();
        let mut adaptive = AdaptiveBitrate::new(4, now, feedback);
        assert_eq!(adaptive.update_target(now, feedback), 4_000_000);
        feedback.viewers = 1;
        assert_eq!(adaptive.update_target(now, feedback), 2_500_000);
        feedback.viewers = 2;
        assert_eq!(adaptive.update_target(now, feedback), 1_250_000);
        feedback.viewers = 5;
        assert_eq!(adaptive.update_target(now, feedback), 500_000);
        feedback.viewers = 1;
        assert_eq!(adaptive.update_target(now, feedback), 2_500_000);
    }

    #[test]
    fn a_clear_path_ramps_up_to_the_configured_maximum() {
        let start = Instant::now();
        let feedback = VideoEgressFeedback {
            viewers: 2,
            ..Default::default()
        };
        let mut adaptive = AdaptiveBitrate::new(5, start, feedback);
        let sample_at = |sample| start + SAMPLE_PERIOD * sample;
        for sample in 1..4 {
            assert_eq!(
                adaptive.update_target(sample_at(sample), feedback),
                1_250_000
            );
        }
        assert_eq!(adaptive.update_target(sample_at(4), feedback), 1_562_500);
        for sample in 5..16 {
            adaptive.update_target(sample_at(sample), feedback);
        }
        assert_eq!(adaptive.update_target(sample_at(16), feedback), 2_500_000);
        assert_eq!(
            adaptive.update_target(sample_at(16), VideoEgressFeedback::default()),
            5_000_000
        );
        assert_eq!(adaptive.update_target(sample_at(17), feedback), 1_250_000);
    }

    #[test]
    fn rising_delay_cuts_the_total_without_waiting_for_write_pressure() {
        let start = Instant::now();
        let mut feedback = VideoEgressFeedback {
            viewers: 2,
            ..Default::default()
        };
        let mut adaptive = AdaptiveBitrate::new(5, start, feedback);
        let sample_at = |sample| start + SAMPLE_PERIOD * sample;
        feedback.delay_samples = 1;
        assert_eq!(adaptive.update_target(sample_at(1), feedback), 833_333);
        feedback.delay_samples += 1;
        assert_eq!(adaptive.update_target(sample_at(2), feedback), 833_333);
        for sample in 3..22 {
            assert_eq!(adaptive.update_target(sample_at(sample), feedback), 833_333);
        }
        assert_eq!(adaptive.update_target(sample_at(22), feedback), 916_666);
        for sample in 23..36 {
            feedback.delay_samples += 1;
            adaptive.update_target(sample_at(sample), feedback);
        }
        assert_eq!(adaptive.update_target(sample_at(36), feedback), 500_000);
    }

    #[test]
    fn write_pressure_must_be_consecutive_and_sample_gaps_break_the_streak() {
        let start = Instant::now();
        let mut feedback = VideoEgressFeedback {
            viewers: 1,
            ..Default::default()
        };
        let mut adaptive = AdaptiveBitrate::new(8, start, feedback);
        let sample_at = |sample| start + SAMPLE_PERIOD * sample;
        feedback.blocked_writes = 1;
        assert_eq!(adaptive.update_target(sample_at(1), feedback), 2_500_000);
        feedback.blocked_writes = 5;
        assert_eq!(adaptive.update_target(sample_at(10), feedback), 2_500_000);
        feedback.blocked_writes = 6;
        assert_eq!(adaptive.update_target(sample_at(11), feedback), 1_875_000);
    }
}
