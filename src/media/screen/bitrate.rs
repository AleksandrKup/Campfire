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
const HIGH_LATENCY_STARTUP_CLEAR_SAMPLES: u8 = 12;
const MINIMUM_BITS_PER_SECOND: u64 = 1_000_000;
const STARTUP_BITS_PER_SECOND: u64 = 2_500_000;
const HIGH_LATENCY_STARTUP_BITS_PER_SECOND: u64 = 1_500_000;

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
            total_bits_per_second: startup_bitrate(maximum_bits_per_second, feedback),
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
        self.apply_new_high_latency(feedback);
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
            self.total_bits_per_second = startup_bitrate(self.maximum_bits_per_second, feedback);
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
        let congested = feedback.delay_samples != self.last_feedback.delay_samples
            || feedback.loss_samples != self.last_feedback.loss_samples;
        let blocked = feedback.blocked_writes != self.last_feedback.blocked_writes;
        self.apply_new_high_latency(feedback);
        self.last_sample = now;
        self.last_feedback = feedback;

        if congested || blocked {
            self.clear_samples = 0;
            self.blocked_samples = if blocked { self.blocked_samples + 1 } else { 0 };
            if (congested || self.blocked_samples >= 2)
                && self.last_reduction.is_none_or(|previous| {
                    now.saturating_duration_since(previous) >= REDUCTION_INTERVAL
                })
            {
                self.blocked_samples = 0;
                self.probing_capacity = false;
                self.last_reduction = Some(now);
                let reduced = if congested {
                    self.total_bits_per_second * 2 / 3
                } else {
                    self.total_bits_per_second * 3 / 4
                };
                self.total_bits_per_second = reduced.max(MINIMUM_BITS_PER_SECOND);
            }
        } else {
            self.blocked_samples = 0;
            self.clear_samples += 1;
            let clear_samples_needed =
                match (self.probing_capacity, feedback.high_latency_path_active) {
                    (true, false) => STARTUP_CLEAR_SAMPLES,
                    (true, true) => HIGH_LATENCY_STARTUP_CLEAR_SAMPLES,
                    (false, _) => CLEAR_SAMPLES,
                };
            if self.clear_samples >= clear_samples_needed {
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

    fn apply_new_high_latency(&mut self, feedback: VideoEgressFeedback) {
        if self.probing_capacity
            && feedback.high_latency_path_active
            && !self.last_feedback.high_latency_path_active
        {
            self.total_bits_per_second = self
                .total_bits_per_second
                .min(HIGH_LATENCY_STARTUP_BITS_PER_SECOND);
            self.clear_samples = 0;
        }
    }
}

fn startup_bitrate(maximum_bits_per_second: u64, feedback: VideoEgressFeedback) -> u64 {
    let startup_bits_per_second = if feedback.high_latency_path_active {
        HIGH_LATENCY_STARTUP_BITS_PER_SECOND
    } else {
        STARTUP_BITS_PER_SECOND
    };
    maximum_bits_per_second.min(startup_bits_per_second)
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
    fn loss_limits_video_until_a_clear_path_allows_recovery() {
        let start = Instant::now();
        let mut feedback = VideoEgressFeedback {
            viewers: 2,
            ..Default::default()
        };
        let mut adaptive = AdaptiveBitrate::new(5, start, feedback);
        feedback.loss_samples += 1;
        assert_eq!(
            adaptive.update_target(start + SAMPLE_PERIOD, feedback),
            833_333
        );
        for sample in 2..21 {
            assert_eq!(
                adaptive.update_target(start + SAMPLE_PERIOD * sample, feedback),
                833_333
            );
        }
        assert_eq!(
            adaptive.update_target(start + SAMPLE_PERIOD * 21, feedback),
            916_666
        );
    }

    #[test]
    fn high_latency_starts_cautiously_then_the_fast_path_recovers() {
        let start = Instant::now();
        let mut feedback = VideoEgressFeedback {
            viewers: 2,
            ..Default::default()
        };
        let mut adaptive = AdaptiveBitrate::new(5, start, feedback);
        feedback.high_latency_path_active = true;
        let sample_at = |sample| start + SAMPLE_PERIOD * sample;
        for sample in 1..12 {
            assert_eq!(adaptive.update_target(sample_at(sample), feedback), 750_000);
        }
        assert_eq!(adaptive.update_target(sample_at(12), feedback), 937_500);
        feedback.high_latency_path_active = false;
        for sample in 13..16 {
            assert_eq!(adaptive.update_target(sample_at(sample), feedback), 937_500);
        }
        assert_eq!(adaptive.update_target(sample_at(16), feedback), 1_171_875);
    }

    #[test]
    fn a_known_slow_path_sets_the_initial_video_budget() {
        let now = Instant::now();
        let mut feedback = VideoEgressFeedback {
            viewers: 2,
            high_latency_path_active: true,
            ..Default::default()
        };
        let mut adaptive = AdaptiveBitrate::new(5, now, feedback);
        assert_eq!(adaptive.update_target(now, feedback), 750_000);
        feedback.viewers = 0;
        assert_eq!(
            adaptive.update_target(now + SAMPLE_PERIOD, feedback),
            5_000_000
        );
        feedback.viewers = 2;
        assert_eq!(
            adaptive.update_target(now + SAMPLE_PERIOD, feedback),
            750_000
        );
    }

    #[test]
    fn resetting_samples_applies_new_high_latency_without_restarting_a_known_path() {
        let start = Instant::now();
        let mut feedback = VideoEgressFeedback {
            viewers: 2,
            ..Default::default()
        };
        let mut adaptive = AdaptiveBitrate::new(5, start, feedback);
        assert_eq!(adaptive.update_target(start, feedback), 1_250_000);
        feedback.high_latency_path_active = true;
        let reset = start + SAMPLE_PERIOD;
        adaptive.reset_samples(reset, feedback);
        assert_eq!(adaptive.update_target(reset, feedback), 750_000);
        for sample in 1..=u32::from(HIGH_LATENCY_STARTUP_CLEAR_SAMPLES) {
            adaptive.update_target(reset + SAMPLE_PERIOD * sample, feedback);
        }
        let later = reset + SAMPLE_PERIOD * u32::from(HIGH_LATENCY_STARTUP_CLEAR_SAMPLES);
        adaptive.reset_samples(later, feedback);
        assert_eq!(adaptive.update_target(later, feedback), 937_500);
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
