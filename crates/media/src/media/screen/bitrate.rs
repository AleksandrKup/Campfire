use crate::media::video::{StreamStatistics, VideoEncoder};
use campfire_networking::video_wire::VideoEgressFeedback;
use std::{
    sync::atomic::Ordering,
    time::{Duration, Instant},
};

#[cfg(feature = "test-support")]
pub(crate) mod fixture;

const SAMPLE_PERIOD: Duration = Duration::from_millis(250);
const REDUCTION_INTERVAL: Duration = Duration::from_secs(1);
const HEADROOM_HOLD: Duration = Duration::from_secs(5);
const CLEAR_SAMPLES: u8 = 20;
const STARTUP_CLEAR_SAMPLES: u8 = 4;
const HIGH_LATENCY_STARTUP_CLEAR_SAMPLES: u8 = 12;
const MINIMUM_BITS_PER_SECOND: u64 = 1_000_000;
const MOTION_BPS_PER_VIEWER: u64 = 2_000_000;
const STARTUP_BITS_PER_SECOND: u64 = 2_500_000;
const CAUTIOUS_STARTUP_BITS_PER_SECOND: u64 = 1_500_000;
const SMOOTH_PROBE_THRESHOLD: u64 = 40_000_000;

/// Only a freshly increased automatic target can be withdrawn by a single
/// RTT excursion. Sustained congestion is handled separately by update_budget.
#[derive(Default)]
struct Probe {
    pending: Option<RateIncrease>,
    last_rise: Option<Instant>,
    withdrawn: Option<Instant>,
}

struct RateIncrease {
    at: Instant,
    previous: u64,
    confirmed: u64,
}

impl Probe {
    fn raised(&mut self, now: Instant, prior_budget: u64) {
        // Frequent brief rises before a probe are ordinary path jitter.
        // They do not prove that our next increase caused queueing.
        if self
            .last_rise
            .is_some_and(|last| now.saturating_duration_since(last) < Duration::from_secs(1))
        {
            return;
        }
        // With fast 250 ms steps the preceding step may still be in flight.
        let confirmed = self
            .pending
            .as_ref()
            .filter(|step| now.saturating_duration_since(step.at) < SAMPLE_PERIOD * 2)
            .map_or(prior_budget, |step| step.previous);
        self.pending = Some(RateIncrease {
            at: now,
            previous: prior_budget,
            confirmed,
        });
    }

    fn observe_rise(&mut self, now: Instant, budget: &mut u64) {
        self.last_rise = Some(now);
        if let Some(step) = self.pending.take()
            && now.saturating_duration_since(step.at) <= SAMPLE_PERIOD * 3
        {
            *budget = (*budget).min(step.confirmed);
            self.withdrawn = Some(now);
        }
    }

    fn holding(&self, now: Instant) -> bool {
        self.withdrawn
            .is_some_and(|start| now.saturating_duration_since(start) < HEADROOM_HOLD)
    }
}

pub(super) struct AdaptiveBitrate {
    minimum_total_bps: u64,
    manual_limit_bps: Option<u64>,
    total_bits_per_second: u64,
    encoder_bits_per_second: u64,
    codec_limit_bps: Option<u64>,
    last_sample: Instant,
    last_reduction: Option<Instant>,
    reduction_viewers: usize,
    loss_backoff_active: bool,
    last_loss_sample: Option<Instant>,
    recent_loss_load_bps: u64,
    last_capacity_reduction: Option<Instant>,
    last_capacity_reduction_had_blocked_writes: bool,
    last_feedback: VideoEgressFeedback,
    blocked_samples: u8,
    clear_samples: u8,
    probing_capacity: bool,
    probe: Probe,
    can_adjust: bool,
}

impl AdaptiveBitrate {
    pub(super) fn new(
        minimum_mbps: u32,
        limit_mbps: Option<u32>,
        now: Instant,
        feedback: VideoEgressFeedback,
    ) -> Self {
        let manual_limit_bps = limit_mbps.map(|limit| u64::from(limit) * 1_000_000);
        let minimum_total_bps = u64::from(minimum_mbps) * 1_000_000;
        Self {
            minimum_total_bps,
            manual_limit_bps,
            total_bits_per_second: startup_bitrate(manual_limit_bps, feedback)
                .max(minimum_total_bps),
            encoder_bits_per_second: 0,
            codec_limit_bps: None,
            last_sample: now,
            last_reduction: None,
            reduction_viewers: 0,
            loss_backoff_active: false,
            last_loss_sample: None,
            recent_loss_load_bps: 0,
            last_capacity_reduction: None,
            last_capacity_reduction_had_blocked_writes: false,
            last_feedback: feedback,
            blocked_samples: 0,
            clear_samples: 0,
            probing_capacity: true,
            probe: Probe::default(),
            can_adjust: true,
        }
    }

    fn audience_restarted(&self, feedback: VideoEgressFeedback) -> bool {
        feedback.viewers == 0
            || self.last_feedback.viewers == 0
            || feedback.audience_epoch != self.last_feedback.audience_epoch
    }

    fn account_for_departures(&mut self, viewers: usize) {
        if self.manual_limit_bps.is_none() && self.last_feedback.viewers > viewers {
            // Probe the freed capacity before raising a remaining stream.
            self.total_bits_per_second = (self.total_bits_per_second
                / self.last_feedback.viewers as u64)
                .saturating_mul(viewers as u64);
            self.clear_samples = 0;
        }
    }

    pub(super) fn pause(&mut self, statistics: &StreamStatistics) {
        self.reset_samples(Instant::now(), VideoEgressFeedback::default());
        self.record_encoder_bitrate(statistics, 0);
    }

    pub(super) fn reset_samples(&mut self, now: Instant, feedback: VideoEgressFeedback) {
        // A worker can miss the zero-viewer interval entirely, especially
        // while a static surface is held for a local preview.
        if self.last_feedback.viewers != feedback.viewers || self.audience_restarted(feedback) {
            self.probe = Probe::default();
        }
        if self.audience_restarted(feedback) {
            self.total_bits_per_second =
                startup_bitrate(self.manual_limit_bps, feedback).max(self.minimum_total_bps);
            self.probing_capacity = true;
            self.last_reduction = None;
            self.loss_backoff_active = false;
            self.last_loss_sample = None;
            self.last_capacity_reduction = None;
            self.last_capacity_reduction_had_blocked_writes = false;
        } else {
            self.account_for_departures(feedback.viewers);
        }
        self.recent_loss_load_bps = 0;
        self.reduction_viewers = 0;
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
        self.codec_limit_bps = None;
        let target = self.update_target(
            Instant::now(),
            feedback,
            statistics.measured_bits_per_second(),
        );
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
        reopen: impl FnOnce(u64) -> anyhow::Result<VideoEncoder>,
    ) -> anyhow::Result<()> {
        let within_limits = self
            .encoder_range(feedback.viewers)
            .contains(&self.encoder_bits_per_second);
        if !self.can_adjust && within_limits {
            return Ok(());
        }
        let target = self.update_target(
            Instant::now(),
            feedback,
            statistics.measured_bits_per_second(),
        );
        if target == self.encoder_bits_per_second {
            return Ok(());
        }
        if let Err(error) = encoder.set_bitrate(target) {
            eprintln!("live video bitrate: {error:#}");
            if self.manual_limit_bps.is_some() && within_limits {
                self.can_adjust = false;
                statistics
                    .bitrate_adjustment_unavailable
                    .store(true, Ordering::Relaxed);
                return Ok(());
            }
            // Some encoders only accept increases up to their opening bitrate.
            // The replacement begins a new decodable session with a keyframe.
            match reopen(target) {
                Ok(replacement) => std::mem::replace(encoder, replacement).retire(),
                Err(error) if within_limits && target > self.encoder_bits_per_second => {
                    eprintln!("video encoder declined higher bitrate: {error:#}");
                    self.codec_limit_bps = Some(self.encoder_bits_per_second);
                    return Ok(());
                }
                Err(error) => return Err(error),
            }
            // Reopening on every upward probe interrupts software encoding. Finish
            // the cautious first step, then switch to the steady cadence.
            self.probing_capacity &= self.manual_limit_bps.is_none()
                && !feedback.high_latency_path_active
                && self.total_bits_per_second <= STARTUP_BITS_PER_SECOND;
            self.clear_samples = 0;
        }
        self.can_adjust = true;
        statistics
            .bitrate_adjustment_unavailable
            .store(false, Ordering::Relaxed);
        self.record_encoder_bitrate(statistics, target);
        Ok(())
    }

    fn encoder_range(&self, viewers: usize) -> std::ops::RangeInclusive<u64> {
        // The local preview uses the same encoder without consuming an upload slot.
        let copies = viewers.max(1) as u64;
        let floor = (self.minimum_total_bps / copies).max(1);
        let ceiling = self
            .manual_limit_bps
            .map_or(i32::MAX as u64, |total| (total / copies).max(1));
        floor..=ceiling
    }

    fn record_encoder_bitrate(&mut self, statistics: &StreamStatistics, target: u64) {
        self.encoder_bits_per_second = target;
        statistics
            .target_bits_per_second
            .store(target, Ordering::Relaxed);
    }

    fn update_target(
        &mut self,
        now: Instant,
        feedback: VideoEgressFeedback,
        encoded_bps: u64,
    ) -> u64 {
        let range = self.encoder_range(feedback.viewers);
        if self
            .codec_limit_bps
            .is_some_and(|limit| limit < *range.start())
        {
            // Fewer viewers can raise the required rate above a previous session's limit.
            self.codec_limit_bps = None;
        }
        if self.audience_restarted(feedback) {
            self.reset_samples(now, feedback);
        }
        if feedback.viewers == 0 {
            return self
                .manual_limit_bps
                .unwrap_or(self.total_bits_per_second)
                .min(self.codec_limit_bps.unwrap_or(u64::MAX));
        }
        let viewers = feedback.viewers as u64;
        let same_audience = self.last_feedback.viewers == feedback.viewers;
        if !same_audience || feedback.high_latency_path_active {
            self.probe = Probe::default();
            self.recent_loss_load_bps = 0;
            self.reduction_viewers = 0;
            if !same_audience {
                self.clear_samples = 0;
            }
        } else if self.last_feedback.queue_rises != feedback.queue_rises {
            self.last_feedback.queue_rises = feedback.queue_rises;
            self.probe
                .observe_rise(now, &mut self.total_bits_per_second);
        }
        self.account_for_departures(feedback.viewers);
        let prior_budget = self.total_bits_per_second;
        if now.saturating_duration_since(self.last_sample) >= SAMPLE_PERIOD {
            self.update_budget(now, feedback, encoded_bps);
        } else {
            self.last_feedback.viewers = feedback.viewers;
        }
        // Both supported encoders accept a 32-bit bitrate. This bounds the codec's
        // input per viewer, while the total budget remains shared across the uplink.
        let codec_limit = self.codec_limit_bps.unwrap_or(i32::MAX as u64);
        self.total_bits_per_second = self
            .total_bits_per_second
            .max(self.minimum_total_bps)
            .min(codec_limit.saturating_mul(viewers));
        if self.total_bits_per_second > prior_budget
            && self.manual_limit_bps.is_none()
            && same_audience
            && !feedback.high_latency_path_active
        {
            self.probe.raised(now, prior_budget);
        }
        let mut per_viewer_limit = codec_limit;
        // A delivery estimate on an idle/clean path can reflect only what the app
        // offered. Hold a margin after pressure, then resume small demand-driven probes.
        // A configured maximum is still a ceiling: after actual pressure the
        // measured path needs the same voice headroom in either bitrate mode.
        if self
            .last_capacity_reduction
            .is_some_and(|last| now.saturating_duration_since(last) <= HEADROOM_HOLD)
            && let Some(estimate) = feedback.bandwidth_estimate_bps
            && (self.last_capacity_reduction_had_blocked_writes
                || estimate >= (MINIMUM_BITS_PER_SECOND * 5 / 4).max(encoded_bps / 4))
        {
            let minimum = if self.last_capacity_reduction_had_blocked_writes {
                1
            } else {
                self.motion_budget(now, feedback, encoded_bps)
            };
            per_viewer_limit =
                per_viewer_limit.min(estimate.saturating_sub(estimate.div_ceil(5)).max(minimum));
        }
        // An estimate during the hold protects voice, but it must not permanently
        // overwrite the budget. On expiry retain the actual congestion backoff.
        (self.total_bits_per_second / viewers)
            .min(per_viewer_limit)
            .clamp(*range.start(), *range.end())
    }

    fn update_budget(&mut self, now: Instant, feedback: VideoEgressFeedback, encoded_bps: u64) {
        let viewers = feedback.viewers as u64;
        let same_audience = feedback.viewers == self.last_feedback.viewers;
        let offered_bps = encoded_bps.saturating_mul(viewers);
        let group_motion_budget = self
            .motion_budget(now, feedback, encoded_bps)
            .saturating_mul(viewers);
        if now.saturating_duration_since(self.last_sample) >= Duration::from_secs(2) {
            self.blocked_samples = 0;
            self.clear_samples = 0;
        }
        let delayed = feedback.delay_samples != self.last_feedback.delay_samples;
        let losing = feedback.loss_samples != self.last_feedback.loss_samples;
        let congested = delayed || losing;
        let blocked = feedback.blocked_writes != self.last_feedback.blocked_writes;
        if delayed || blocked {
            self.recent_loss_load_bps = 0;
        }
        // End a loss episode independently of whether a static scene needs more bitrate.
        if self
            .last_loss_sample
            .is_some_and(|last| now.saturating_duration_since(last) >= HEADROOM_HOLD)
        {
            self.loss_backoff_active = false;
        }
        if losing {
            self.last_loss_sample = Some(now);
        }
        self.apply_new_high_latency(feedback);
        self.last_sample = now;
        self.last_feedback = feedback;

        if congested || blocked {
            self.probe = Probe::default();
            self.clear_samples = 0;
            self.blocked_samples = if blocked {
                self.blocked_samples.saturating_add(1)
            } else {
                0
            };
            let sustained_blocking = self.blocked_samples >= 2;
            let capacity_pressure = delayed || sustained_blocking;
            if (capacity_pressure || (losing && !self.loss_backoff_active))
                && self.last_reduction.is_none_or(|previous| {
                    now.saturating_duration_since(previous) >= REDUCTION_INTERVAL
                })
            {
                if capacity_pressure {
                    self.last_capacity_reduction_had_blocked_writes = blocked;
                    self.blocked_samples = 0;
                }
                self.probing_capacity = false;
                self.last_reduction = Some(now);
                self.reduction_viewers = feedback.viewers;
                if capacity_pressure {
                    self.last_capacity_reduction = Some(now);
                }
                if losing
                    && !blocked
                    && !delayed
                    && self.manual_limit_bps.is_none()
                    && !feedback.high_latency_path_active
                    && self
                        .last_capacity_reduction
                        .is_none_or(|last| now.saturating_duration_since(last) > HEADROOM_HOLD)
                {
                    // An isolated loss still takes the full backoff. Remember only
                    // what the encoder was actually sending for a short recovery.
                    self.recent_loss_load_bps = offered_bps.min(self.total_bits_per_second);
                }
                self.loss_backoff_active |= losing;
                // A static scene may use only a fraction of the target. Back off
                // from the traffic actually competing with voice if it is lower.
                // Random path loss can persist at any sending rate. Back off once,
                // then require queue/delay pressure before cutting again. A static
                // scene's small payload is not evidence of a small path capacity.
                let loaded = if sustained_blocking && offered_bps > 0 {
                    self.total_bits_per_second.min(offered_bps)
                } else {
                    self.total_bits_per_second
                };
                let reduced = loaded - loaded.div_ceil(if congested { 3 } else { 4 });
                // Only sustained blocking justifies driving automatic video below
                // the baseline budget. This budget is shared across all viewers.
                let minimum = if sustained_blocking && self.manual_limit_bps.is_none() {
                    1
                } else {
                    group_motion_budget.max(MINIMUM_BITS_PER_SECOND)
                };
                self.total_bits_per_second = reduced.max(minimum).min(self.total_bits_per_second);
            }
        } else {
            self.blocked_samples = 0;
            // A quiet scene may never use enough of a reduced budget to trigger
            // normal probing. Recover to the conservative startup budget after
            // a clear interval so the next scene starts with usable headroom.
            let recovery_floor = if feedback.high_latency_path_active {
                CAUTIOUS_STARTUP_BITS_PER_SECOND
            } else {
                STARTUP_BITS_PER_SECOND
            };
            let recovering_below_startup = self.last_capacity_reduction.is_some()
                && self.total_bits_per_second < recovery_floor;
            let low_demand =
                self.manual_limit_bps.is_none() && offered_bps < self.total_bits_per_second / 2;
            if self.probe.holding(now) || (low_demand && !recovering_below_startup) {
                self.clear_samples = 0;
                return;
            }
            self.clear_samples += 1;
            let recovery_ceiling =
                feedback
                    .bandwidth_estimate_bps
                    .map_or(self.recent_loss_load_bps, |estimate| {
                        self.recent_loss_load_bps
                            .min((estimate - estimate.div_ceil(5)).saturating_mul(viewers))
                    });
            let recovering_loss = !low_demand
                && self.total_bits_per_second < recovery_ceiling
                && self
                    .last_reduction
                    .is_some_and(|last| now.saturating_duration_since(last) <= HEADROOM_HOLD);
            let recovering_motion = self.reduction_viewers == feedback.viewers
                && self.total_bits_per_second < group_motion_budget
                && !(self.last_capacity_reduction_had_blocked_writes
                    && self
                        .last_capacity_reduction
                        .is_some_and(|last| now.saturating_duration_since(last) <= HEADROOM_HOLD));
            // A 25% jump at hundreds of Mbit/s can fill the router queue
            // before a delay sample arrives. Probe in smaller steps each tick.
            let smooth_probe = same_audience
                && self.probing_capacity
                && self.manual_limit_bps.is_none()
                && !feedback.high_latency_path_active
                && self.total_bits_per_second >= SMOOTH_PROBE_THRESHOLD;
            let clear_samples_needed =
                match (self.probing_capacity, feedback.high_latency_path_active) {
                    (true, false) if smooth_probe => 1,
                    (true, false) => STARTUP_CLEAR_SAMPLES,
                    (true, true) => HIGH_LATENCY_STARTUP_CLEAR_SAMPLES,
                    (false, false) if recovering_motion || recovering_loss => STARTUP_CLEAR_SAMPLES,
                    (false, _) => CLEAR_SAMPLES,
                };
            if self.clear_samples >= clear_samples_needed {
                self.clear_samples = 0;
                let recovery = if smooth_probe {
                    self.total_bits_per_second / 24
                } else if self.probing_capacity {
                    let step = self.total_bits_per_second / 4;
                    if has_startup_headroom(feedback) && self.manual_limit_bps.is_none() {
                        step.max(STARTUP_BITS_PER_SECOND.saturating_sub(self.total_bits_per_second))
                    } else {
                        step
                    }
                } else {
                    let step_limit = if recovering_loss || recovering_motion {
                        1_000_000u64.saturating_mul(viewers)
                    } else {
                        1_000_000
                    };
                    self.total_bits_per_second.div_ceil(10).min(step_limit)
                };
                self.total_bits_per_second = self.total_bits_per_second.saturating_add(recovery);
                if recovering_loss && !recovering_motion {
                    self.total_bits_per_second = self.total_bits_per_second.min(recovery_ceiling);
                }
                if low_demand {
                    self.total_bits_per_second = self.total_bits_per_second.min(recovery_floor);
                }
                if let Some(limit) = self.manual_limit_bps {
                    self.total_bits_per_second = self.total_bits_per_second.min(limit);
                }
            }
        }
    }

    fn motion_budget(&self, now: Instant, feedback: VideoEgressFeedback, encoded_bps: u64) -> u64 {
        // A target for motion is useful on a proven path. During startup it
        // can consume the whole uplink before voice or QUIC overhead fits.
        // Delay samples already require an elevated RTT for at least 250 ms.
        let below_motion = self.total_bits_per_second
            < MOTION_BPS_PER_VIEWER.saturating_mul(feedback.viewers as u64);
        let new_delays = feedback
            .delay_samples
            .saturating_sub(self.last_feedback.delay_samples);
        let cautious_probe =
            self.probing_capacity && self.total_bits_per_second < STARTUP_BITS_PER_SECOND;
        let queue_pressure = new_delays > 1
            || new_delays == 1
                && (cautious_probe
                    || feedback.viewers > 1 && (self.probing_capacity || below_motion));
        let reserving_headroom = below_motion
            && self
                .last_capacity_reduction
                .is_some_and(|last| now.saturating_duration_since(last) <= HEADROOM_HOLD);
        // On a clear path an estimate can simply track reduced encoder output.
        if !queue_pressure
            && !reserving_headroom
            && self.manual_limit_bps.is_none()
            && !feedback.high_latency_path_active
            && encoded_bps >= MINIMUM_BITS_PER_SECOND * 3 / 4
        {
            MOTION_BPS_PER_VIEWER
        } else {
            1
        }
    }

    fn apply_new_high_latency(&mut self, feedback: VideoEgressFeedback) {
        if self.probing_capacity
            && feedback.high_latency_path_active
            && !self.last_feedback.high_latency_path_active
        {
            self.total_bits_per_second = self
                .total_bits_per_second
                .min(CAUTIOUS_STARTUP_BITS_PER_SECOND)
                .max(self.minimum_total_bps);
            self.clear_samples = 0;
        }
    }
}

fn has_startup_headroom(feedback: VideoEgressFeedback) -> bool {
    feedback.viewers == 1
        && !feedback.high_latency_path_active
        && feedback
            .bandwidth_estimate_bps
            .is_some_and(|estimate| estimate >= STARTUP_BITS_PER_SECOND * 5 / 4)
}

fn startup_bitrate(manual_limit_bps: Option<u64>, feedback: VideoEgressFeedback) -> u64 {
    // A cached estimate can belong to the previous audience for a second.
    // Wait for four clean samples before using it for an early step up.
    let unproven_single_path = feedback.viewers == 1 && manual_limit_bps.is_none();
    let startup_bits_per_second = if feedback.high_latency_path_active || unproven_single_path {
        CAUTIOUS_STARTUP_BITS_PER_SECOND
    } else {
        STARTUP_BITS_PER_SECOND
    };
    manual_limit_bps.map_or(startup_bits_per_second, |limit| {
        limit.min(startup_bits_per_second)
    })
}

#[cfg(feature = "test-support")]
pub(crate) mod tests {
    use super::*;

    // These are steady-state loss and delay cases, after a known fast start.
    fn established_stream(now: Instant, feedback: VideoEgressFeedback) -> AdaptiveBitrate {
        let initial_path = VideoEgressFeedback {
            bandwidth_estimate_bps: Some(5_000_000),
            ..feedback
        };
        let start = now - SAMPLE_PERIOD * u32::from(STARTUP_CLEAR_SAMPLES);
        let mut session = AdaptiveBitrate::new(0, None, start, initial_path);
        for tick in 1..=u32::from(STARTUP_CLEAR_SAMPLES) {
            session.update_target(
                start + SAMPLE_PERIOD * tick,
                initial_path,
                CAUTIOUS_STARTUP_BITS_PER_SECOND,
            );
        }
        assert_eq!(session.total_bits_per_second, STARTUP_BITS_PER_SECOND);
        session
    }

    pub fn configured_floor_is_shared_at_start_under_pressure_and_after_viewer_changes() {
        for ceiling in [None, Some(80), Some(40)] {
            let start = Instant::now();
            let mut feedback = VideoEgressFeedback {
                viewers: 2,
                high_latency_path_active: true,
                bandwidth_estimate_bps: Some(500_000),
                ..Default::default()
            };
            let mut adaptive = AdaptiveBitrate::new(40, ceiling, start, feedback);
            let stats = StreamStatistics::default();
            assert_eq!(adaptive.prepare_encoder(&stats, feedback), 20_000_000);
            for (tick, viewers) in [2, 2, 4, 4, 1].into_iter().enumerate() {
                feedback.viewers = viewers;
                feedback.blocked_writes += 1;
                feedback.delay_samples += 1;
                feedback.loss_samples += 1;
                let target = adaptive.update_target(
                    start + Duration::from_secs(tick as u64 + 1),
                    feedback,
                    100_000,
                );
                assert_eq!(target, 40_000_000 / viewers as u64);
                assert_eq!(adaptive.total_bits_per_second, 40_000_000);
            }
            feedback.viewers = 0;
            feedback.high_latency_path_active = false;
            assert_eq!(
                adaptive.update_target(start + Duration::from_secs(6), feedback, 0),
                u64::from(ceiling.unwrap_or(40)) * 1_000_000
            );
            feedback.high_latency_path_active = true;
            assert_eq!(
                adaptive.update_target(start + Duration::from_secs(7), feedback, 0),
                u64::from(ceiling.unwrap_or(40)) * 1_000_000
            );
        }
    }

    pub fn configured_floor_allows_recovery_and_preserves_the_manual_ceiling() {
        let start = Instant::now();
        let feedback = VideoEgressFeedback {
            viewers: 2,
            ..Default::default()
        };
        for ceiling in [None, Some(60)] {
            let mut adaptive = AdaptiveBitrate::new(40, ceiling, start, feedback);
            let mut target = 20_000_000;
            for tick in 1..=100 {
                target = adaptive.update_target(start + SAMPLE_PERIOD * tick, feedback, target);
                assert!(target >= 20_000_000);
                if ceiling.is_some() {
                    assert!(target <= 30_000_000);
                }
            }
            if ceiling.is_some() {
                assert_eq!(target, 30_000_000);
            } else {
                assert!(target > 100_000_000);
            }
        }
    }

    pub fn stable_audiences_recover_per_viewer_inside_the_shared_upload_budget() {
        for viewers in [1, 2, 4, 20] {
            let start = Instant::now();
            let mut feedback = VideoEgressFeedback {
                viewers,
                ..Default::default()
            };
            let mut adaptive = AdaptiveBitrate::new(0, None, start, feedback);
            // All copies shared this measured upload before the loss.
            adaptive.total_bits_per_second = 6_000_000 * viewers as u64;
            feedback.loss_samples += 1;
            let mut rate = adaptive.update_target(start + SAMPLE_PERIOD, feedback, 5_600_000);
            assert_eq!(rate, 4_000_000);
            feedback.bandwidth_estimate_bps = Some(6_500_000);
            for tick in 2..=17 {
                rate = adaptive.update_target(start + SAMPLE_PERIOD * tick, feedback, rate);
                assert!(rate <= 5_200_000);
            }
            assert_eq!(rate, 5_200_000);
            assert_eq!(adaptive.total_bits_per_second, rate * viewers as u64);
            feedback.bandwidth_estimate_bps = None;
            for tick in [22, 26, 30, 34] {
                feedback.delay_samples += 1;
                rate = adaptive.update_target(start + SAMPLE_PERIOD * tick, feedback, rate);
            }
            assert_eq!(rate, MOTION_BPS_PER_VIEWER);
            for tick in [38, 39] {
                feedback.blocked_writes += 1;
                rate = adaptive.update_target(start + SAMPLE_PERIOD * tick, feedback, rate);
            }
            assert!(rate < MOTION_BPS_PER_VIEWER);
        }
    }
    pub fn a_brief_loss_recovers_only_the_bitrate_recently_sent_to_one_viewer() {
        let start = Instant::now();
        let mut feedback = VideoEgressFeedback {
            viewers: 1,
            ..Default::default()
        };
        let mut adaptive = AdaptiveBitrate::new(0, None, start, feedback);
        let mut target = adaptive.total_bits_per_second;
        for tick in 1..=16 {
            target = adaptive.update_target(start + SAMPLE_PERIOD * tick, feedback, target);
        }
        let before_loss = target;
        let sent = before_loss * 9 / 10;
        feedback.loss_samples += 1;
        let reduced = adaptive.update_target(start + SAMPLE_PERIOD * 17, feedback, sent);
        assert_eq!(reduced, before_loss - before_loss.div_ceil(3));
        target = reduced;
        for tick in 18..=33 {
            target = adaptive.update_target(start + SAMPLE_PERIOD * tick, feedback, target);
            assert!(target <= sent);
        }
        assert_eq!(
            target, sent,
            "restore the demonstrated load during four clear seconds"
        );

        // A later loss followed by a blocked write invalidates that recovery rate.
        feedback.loss_samples += 1;
        adaptive.update_target(start + SAMPLE_PERIOD * 38, feedback, target);
        feedback.blocked_writes += 1;
        let blocked = adaptive.update_target(start + SAMPLE_PERIOD * 39, feedback, target);
        for tick in 40..=43 {
            assert_eq!(
                adaptive.update_target(start + SAMPLE_PERIOD * tick, feedback, blocked),
                blocked
            );
        }
    }

    pub fn loss_recovery_leaves_room_on_a_slower_path_and_stops_when_viewers_change() {
        let start = Instant::now();
        let mut feedback = VideoEgressFeedback {
            viewers: 1,
            ..Default::default()
        };
        let mut adaptive = established_stream(start, feedback);
        feedback.loss_samples += 1;
        let mut target =
            adaptive.update_target(start + SAMPLE_PERIOD, feedback, STARTUP_BITS_PER_SECOND);
        assert_eq!(target, MOTION_BPS_PER_VIEWER);
        feedback.bandwidth_estimate_bps = Some(2_625_000);
        for tick in 2..=9 {
            target = adaptive.update_target(start + SAMPLE_PERIOD * tick, feedback, target);
        }
        assert_eq!(target, 2_100_000);
        feedback.viewers = 2;
        feedback.bandwidth_estimate_bps = Some(20_000_000);
        for tick in 10..=13 {
            target = adaptive.update_target(start + SAMPLE_PERIOD * tick, feedback, target);
        }
        assert_eq!(target, 1_050_000);
    }

    pub fn busy_single_viewer_stream_preserves_motion_budget_until_writes_block() {
        let now = Instant::now();
        let mut path = VideoEgressFeedback {
            viewers: 1,
            bandwidth_estimate_bps: Some(1_600_000),
            ..Default::default()
        };
        let mut session = established_stream(now, path);
        path.delay_samples = 1;
        assert_eq!(
            session.update_target(now + SAMPLE_PERIOD, path, 1_600_000),
            MOTION_BPS_PER_VIEWER
        );

        let now = Instant::now();
        let mut feedback = VideoEgressFeedback {
            viewers: 1,
            ..Default::default()
        };
        let mut adaptive = established_stream(now, feedback);
        for second in 1..=5 {
            feedback.delay_samples += u64::from(second % 2 == 0);
            feedback.loss_samples += u64::from(second % 2 == 1);
            feedback.bandwidth_estimate_bps = Some(1_600_000);
            assert_eq!(
                adaptive.update_target(now + Duration::from_secs(second), feedback, 1_600_000),
                MOTION_BPS_PER_VIEWER,
            );
        }

        for sample in 24..=25 {
            feedback.blocked_writes += 1;
            adaptive.update_target(now + SAMPLE_PERIOD * sample, feedback, 1_600_000);
        }
        let target = adaptive.update_target(now + SAMPLE_PERIOD * 26, feedback, 1_600_000);
        assert!(target < MOTION_BPS_PER_VIEWER);
        assert!(adaptive.last_capacity_reduction_had_blocked_writes);
    }

    pub fn delay_only_does_not_cap_video_far_below_observed_throughput() {
        let now = Instant::now();
        let clean = VideoEgressFeedback {
            viewers: 1,
            ..Default::default()
        };
        let mut adaptive = established_stream(now, clean);
        let delay = VideoEgressFeedback {
            delay_samples: 1,
            bandwidth_estimate_bps: Some(50_000),
            ..clean
        };
        assert_eq!(
            adaptive.update_target(now + SAMPLE_PERIOD, delay, 500_000),
            1_666_666
        );
        for step in 1..=15 {
            let feedback = VideoEgressFeedback {
                delay_samples: step + 1,
                ..delay
            };
            let target = adaptive.update_target(
                now + SAMPLE_PERIOD + Duration::from_secs(step),
                feedback,
                350_000,
            );
            assert!(target >= MINIMUM_BITS_PER_SECOND);
        }
    }

    pub fn a_clean_static_scene_ends_the_loss_episode_before_motion_returns() {
        let start = Instant::now();
        let mut feedback = VideoEgressFeedback {
            viewers: 1,
            loss_samples: 1,
            ..Default::default()
        };
        let mut adaptive = established_stream(
            start,
            VideoEgressFeedback {
                viewers: 1,
                ..Default::default()
            },
        );
        let first = adaptive.update_target(start + SAMPLE_PERIOD, feedback, 200_000);
        for sample in 2..=241 {
            assert_eq!(
                adaptive.update_target(start + SAMPLE_PERIOD * sample, feedback, 200_000),
                first
            );
        }
        feedback.loss_samples += 1;
        assert!(adaptive.update_target(start + SAMPLE_PERIOD * 242, feedback, 500_000) < first);
    }

    pub fn loss_and_one_blocked_write_do_not_confirm_a_capacity_collapse() {
        let start = Instant::now();
        let feedback = VideoEgressFeedback {
            viewers: 1,
            ..Default::default()
        };
        let mut adaptive = established_stream(start, feedback);
        let pressured = VideoEgressFeedback {
            loss_samples: 1,
            blocked_writes: 1,
            bandwidth_estimate_bps: Some(250_000),
            ..feedback
        };
        assert_eq!(
            adaptive.update_target(start + SAMPLE_PERIOD, pressured, 200_000),
            1_666_666
        );
        assert!(adaptive.last_capacity_reduction.is_none());
        let blocked = VideoEgressFeedback {
            blocked_writes: 2,
            ..pressured
        };
        adaptive.update_target(start + SAMPLE_PERIOD * 5, blocked, 200_000);
        assert!(adaptive.total_bits_per_second <= 200_000);
        assert!(adaptive.last_capacity_reduction.is_some());
    }

    pub fn persistent_loss_without_queue_pressure_does_not_collapse_static_scene_quality() {
        let start = Instant::now();
        let mut feedback = VideoEgressFeedback {
            viewers: 1,
            bandwidth_estimate_bps: Some(250_000),
            ..Default::default()
        };
        let mut adaptive = established_stream(start, feedback);
        for sample in 1..=160 {
            if sample % 4 == 1 {
                feedback.loss_samples += 1;
            }
            let target = adaptive.update_target(start + SAMPLE_PERIOD * sample, feedback, 200_000);
            assert_eq!(
                target, 1_666_666,
                "Persistent loss without queue growth must not repeatedly lower an idle scene's target"
            );
        }
    }

    pub fn queue_pressure_can_still_reduce_a_stream_after_a_loss_only_backoff() {
        let start = Instant::now();
        let mut feedback = VideoEgressFeedback {
            viewers: 1,
            ..Default::default()
        };
        let mut adaptive = established_stream(start, feedback);
        feedback.loss_samples = 1;
        assert_eq!(
            adaptive.update_target(start + SAMPLE_PERIOD, feedback, 200_000),
            1_666_666
        );
        feedback.delay_samples = 1;
        feedback.blocked_writes = 1;
        adaptive.update_target(start + SAMPLE_PERIOD * 4, feedback, 200_000);
        feedback.blocked_writes += 1;
        feedback.bandwidth_estimate_bps = Some(150_000);
        assert_eq!(
            adaptive.update_target(start + SAMPLE_PERIOD * 5, feedback, 200_000),
            120_000
        );
        for sample in 6..=20 {
            feedback.blocked_writes += 1;
            feedback.loss_samples += 1;
            feedback.delay_samples += 1;
            adaptive.update_target(start + SAMPLE_PERIOD * sample, feedback, 100_000);
        }
        assert!(
            adaptive.total_bits_per_second < 100_000,
            "Real queue pressure must retain priority over the quality budget"
        );
    }

    #[cfg(windows)]
    pub fn manual_headroom_is_applied_to_a_running_hardware_4k_encoder() -> anyhow::Result<()> {
        use crate::media::video::{EncodedVideoPacket, VideoDecoder};
        use moq_video::{Frame, I420, Size, Surface};

        let feedback = VideoEgressFeedback {
            viewers: 1,
            ..Default::default()
        };
        let statistics = StreamStatistics::default();
        let mut adaptive =
            AdaptiveBitrate::new(0, Some(40), Instant::now() - SAMPLE_PERIOD, feedback);
        let mut encoder = VideoEncoder::new(3840, 2160, 60, STARTUP_BITS_PER_SECOND)?;
        adaptive.record_encoder_bitrate(&statistics, STARTUP_BITS_PER_SECOND);
        let size = Size::new(3840, 2160);
        let mut pixels = vec![128; I420::len(size)?];
        for (position, pixel) in pixels[..3840 * 2160].iter_mut().enumerate() {
            *pixel = ((position / 3840 + position % 3840) % 200 + 16) as u8;
        }
        let mut frame = Frame::new(
            Surface::I420(I420::new(size, pixels)?),
            moq_net::Timestamp::from_micros(0)?,
        );
        let mut packets = Vec::new();
        for index in 0..24 {
            if index == 12 {
                adaptive.adjust_encoder(
                    &mut encoder,
                    &statistics,
                    VideoEgressFeedback {
                        delay_samples: 1,
                        bandwidth_estimate_bps: Some(2_000_000),
                        ..feedback
                    },
                    |_| {
                        anyhow::bail!("manual hardware reduction must apply to the running session")
                    },
                )?;
                assert_eq!(
                    statistics.target_bits_per_second.load(Ordering::Relaxed),
                    1_600_000
                );
                assert!(adaptive.can_adjust);
                assert!(
                    !statistics
                        .bitrate_adjustment_unavailable
                        .load(Ordering::Relaxed)
                );
            }
            frame.timestamp = moq_net::Timestamp::from_micros(index * 1_000_000 / 60)?;
            packets.extend(encoder.encode(&frame)?);
        }
        packets.extend(encoder.flush()?);
        let mut decoder = VideoDecoder::new();
        let mut session = None;
        let mut decoded = 0;
        for bytes in packets {
            let packet = EncodedVideoPacket::parse(bytes.clone())?;
            assert_eq!((packet.width, packet.height), (3840, 2160));
            assert_eq!(*session.get_or_insert(packet.session), packet.session);
            for frame in decoder.decode(bytes)? {
                assert_eq!(frame.size(), size);
                decoded += 1;
            }
        }
        assert!(decoded >= 22, "only {decoded}/24 synthetic frames decoded");
        println!(
            "hardware manual headroom: 2500000 -> 1600000 bps accepted live; {decoded}/24 decoded at 3840x2160 in one session; no realtime throughput guarantee"
        );
        Ok(())
    }

    pub fn manual_limit_reduces_from_the_actual_load_when_a_static_scene_is_congested() {
        let start = Instant::now();
        let mut feedback = VideoEgressFeedback {
            viewers: 1,
            ..Default::default()
        };
        let mut adaptive = AdaptiveBitrate::new(0, Some(40), start, feedback);
        for sample in 1..=80 {
            adaptive.update_target(start + SAMPLE_PERIOD * sample, feedback, 0);
        }
        assert_eq!(adaptive.total_bits_per_second, 40_000_000);

        feedback.blocked_writes = 1;
        adaptive.update_target(start + SAMPLE_PERIOD * 81, feedback, 4_000_000);
        feedback.blocked_writes += 1;
        feedback.delay_samples += 1;
        let reduced = adaptive.update_target(start + SAMPLE_PERIOD * 82, feedback, 4_000_000);
        assert_eq!(
            reduced, 2_666_666,
            "a 40 Mbps ceiling must not keep congested 4 Mbps traffic above its actual load"
        );
    }

    pub fn manual_limit_reserves_measured_headroom_after_pressure_then_resumes_probing() {
        let start = Instant::now();
        let mut feedback = VideoEgressFeedback {
            viewers: 1,
            bandwidth_estimate_bps: Some(2_000_000),
            ..Default::default()
        };
        let mut adaptive = AdaptiveBitrate::new(0, Some(40), start, feedback);
        for sample in 1..=80 {
            adaptive.update_target(start + SAMPLE_PERIOD * sample, feedback, 0);
        }
        // An estimate on a clean path may only describe the offered load.
        assert_eq!(adaptive.total_bits_per_second, 40_000_000);

        feedback.delay_samples += 1;
        assert_eq!(
            adaptive.update_target(start + SAMPLE_PERIOD * 81, feedback, 0),
            1_600_000,
            "pressure must leave the same measured headroom with or without a manual ceiling"
        );
        for sample in 82..=125 {
            adaptive.update_target(start + SAMPLE_PERIOD * sample, feedback, 0);
        }
        assert!(adaptive.total_bits_per_second > 1_600_000);
        assert!(adaptive.total_bits_per_second <= 40_000_000);
    }

    pub fn manual_limit_headroom_can_fit_a_path_below_the_reduction_floor() {
        let start = Instant::now();
        let mut feedback = VideoEgressFeedback {
            viewers: 1,
            bandwidth_estimate_bps: Some(500_000),
            ..Default::default()
        };
        let mut adaptive = AdaptiveBitrate::new(0, Some(40), start, feedback);
        assert_eq!(adaptive.update_target(start, feedback, 0), 2_500_000);
        feedback.blocked_writes = 1;
        adaptive.update_target(start + SAMPLE_PERIOD, feedback, 0);
        feedback.blocked_writes += 1;
        feedback.delay_samples += 1;
        assert_eq!(
            adaptive.update_target(start + SAMPLE_PERIOD * 2, feedback, 0),
            400_000,
            "the reduction floor must not override the slower measured path after pressure"
        );
    }

    pub fn an_idle_delivery_estimate_expires_without_stranding_the_encoder_target() {
        let start = Instant::now();
        let mut feedback = VideoEgressFeedback {
            viewers: 1,
            ..Default::default()
        };
        let mut adaptive = established_stream(start, feedback);
        let pressure_time = start + SAMPLE_PERIOD;
        feedback.delay_samples += 1;
        feedback.bandwidth_estimate_bps = Some(1_500_000);
        assert_eq!(
            adaptive.update_target(pressure_time, feedback, 0),
            1_200_000
        );

        for sample in 1..=20 {
            assert_eq!(
                adaptive.update_target(pressure_time + SAMPLE_PERIOD * sample, feedback, 200_000),
                1_200_000
            );
        }
        assert_eq!(
            adaptive.update_target(
                pressure_time + HEADROOM_HOLD + SAMPLE_PERIOD,
                feedback,
                200_000
            ),
            1_833_333
        );
        for sample in 22..=160 {
            adaptive.update_target(pressure_time + SAMPLE_PERIOD * sample, feedback, 200_000);
        }
        assert_eq!(adaptive.total_bits_per_second, STARTUP_BITS_PER_SECOND);
    }

    pub fn viewer_changes_apply_immediately_even_below_one_megabit_per_viewer() {
        let now = Instant::now();
        let mut feedback = VideoEgressFeedback::default();
        let mut adaptive = AdaptiveBitrate::new(0, Some(4), now, feedback);
        assert_eq!(adaptive.update_target(now, feedback, 0), 4_000_000);
        feedback.viewers = 1;
        assert_eq!(adaptive.update_target(now, feedback, 0), 2_500_000);
        feedback.viewers = 2;
        assert_eq!(adaptive.update_target(now, feedback, 0), 1_250_000);
        feedback.viewers = 5;
        assert_eq!(adaptive.update_target(now, feedback, 0), 500_000);
        feedback.viewers = 1;
        assert_eq!(adaptive.update_target(now, feedback, 0), 2_500_000);
    }

    fn recent_probes_back_off_on_new_queueing_but_not_on_recurring_jitter() {
        let now = Instant::now();
        let mut path = VideoEgressFeedback {
            viewers: 1,
            ..Default::default()
        };
        let mut stream = AdaptiveBitrate::new(0, None, now, path);
        stream.total_bits_per_second = 60_000_000;
        for tick in 1..=2 {
            assert!(
                stream.update_target(now + SAMPLE_PERIOD * tick, path, 60_000_000) > 60_000_000
            );
        }
        path.queue_rises += 1;
        let hint_time = now + SAMPLE_PERIOD * 2 + Duration::from_millis(100);
        assert_eq!(
            stream.update_target(hint_time, path, 60_000_000),
            60_000_000
        );
        assert_eq!(stream.last_reduction, None);
        for tick in 1..=19 {
            assert_eq!(
                stream.update_target(hint_time + SAMPLE_PERIOD * tick, path, 60_000_000),
                60_000_000
            );
        }
        assert!(stream.update_target(hint_time + HEADROOM_HOLD, path, 60_000_000) > 60_000_000);
        path.audience_epoch += 1;
        path.queue_rises += 1;
        assert_eq!(
            stream.update_target(hint_time + HEADROOM_HOLD, path, 60_000_000),
            CAUTIOUS_STARTUP_BITS_PER_SECOND
        );

        let mut path = VideoEgressFeedback {
            viewers: 1,
            bandwidth_estimate_bps: Some(10_000_000),
            ..Default::default()
        };
        let mut stream = AdaptiveBitrate::new(0, None, now, path);
        let mut rate = stream.update_target(now, path, 0);
        for tick in 1..=16 {
            if tick % 2 == 0 {
                path.queue_rises += 1;
            }
            rate = stream.update_target(now + SAMPLE_PERIOD * tick, path, rate);
        }
        assert!(rate > STARTUP_BITS_PER_SECOND);
        assert!(stream.last_reduction.is_none());
    }

    pub fn automatic_rate_uses_demand_and_shares_the_budget_above_100_mbps() {
        recent_probes_back_off_on_new_queueing_but_not_on_recurring_jitter();
        let now = Instant::now();
        for (estimate, expected) in [
            (None, 1_875_000),
            (Some(2_000_000), 1_875_000),
            (Some(5_000_000), STARTUP_BITS_PER_SECOND),
        ] {
            let mut path = VideoEgressFeedback {
                viewers: 1,
                ..Default::default()
            };
            let mut stream = AdaptiveBitrate::new(0, None, now, path);
            let mut rate = stream.update_target(now, path, 0);
            assert_eq!(rate, CAUTIOUS_STARTUP_BITS_PER_SECOND);
            path.bandwidth_estimate_bps = estimate;
            for step in 1..=4 {
                rate = stream.update_target(now + SAMPLE_PERIOD * step, path, rate);
            }
            assert_eq!(rate, expected);
            if rate < STARTUP_BITS_PER_SECOND {
                path.delay_samples += 1;
                assert!(stream.update_target(now + SAMPLE_PERIOD * 5, path, rate) < rate);
            }
        }

        let start = Instant::now();
        let mut feedback = VideoEgressFeedback {
            viewers: 3,
            ..Default::default()
        };
        let mut adaptive = AdaptiveBitrate::new(0, None, start, feedback);
        let mut target = adaptive.update_target(start, feedback, 0);
        for tick in 1..=100 {
            assert_eq!(
                adaptive.update_target(start + SAMPLE_PERIOD * tick, feedback, 1000),
                target
            );
        }
        for tick in 101..=200 {
            let previous = target;
            target = adaptive.update_target(start + SAMPLE_PERIOD * tick, feedback, target);
            if previous >= SMOOTH_PROBE_THRESHOLD {
                assert!(target > previous && target <= previous + previous.div_ceil(20));
            }
        }
        assert!(
            target > 100_000_000,
            "expected over 100 Mbps even per viewer, got {target}"
        );
        feedback.viewers = 1;
        assert_eq!(
            adaptive.update_target(start + SAMPLE_PERIOD * 201, feedback, target),
            target
        );
        feedback.delay_samples += 1;
        assert!(
            adaptive.update_target(start + SAMPLE_PERIOD * 202, feedback, 36_000_000)
                == target - target.div_ceil(3)
        );
        feedback.viewers = 0;
        assert_eq!(
            adaptive.update_target(start + SAMPLE_PERIOD * 203, feedback, target),
            STARTUP_BITS_PER_SECOND
        );
    }

    pub fn automatic_rate_leaves_space_on_the_slowest_measured_path() {
        // The soft motion floor must not keep two copies at 3.9 Mbps while
        // the uplink is already queueing. Blocked writes are not required.
        for (estimate, expected) in [(2_000_000, 1_302_083), (1_500_000, 1_200_000)] {
            let start = Instant::now();
            let mut feedback = VideoEgressFeedback {
                viewers: 2,
                bandwidth_estimate_bps: Some(estimate),
                ..Default::default()
            };
            let mut adaptive = AdaptiveBitrate::new(0, None, start, feedback);
            let mut rate = 1_250_000;
            for step in 1..=8 {
                rate = adaptive.update_target(start + SAMPLE_PERIOD * step, feedback, rate);
            }
            assert_eq!(rate, 1_953_125);
            feedback.delay_samples += 1;
            for step in 9..=28 {
                rate = adaptive.update_target(start + SAMPLE_PERIOD * step, feedback, rate);
                assert_eq!(rate, expected);
            }
            feedback.bandwidth_estimate_bps = None;
            assert!(adaptive.update_target(start + SAMPLE_PERIOD * 30, feedback, rate) > expected);
        }

        let start = Instant::now();
        let mut feedback = VideoEgressFeedback {
            viewers: 2,
            bandwidth_estimate_bps: Some(30_000_000),
            ..Default::default()
        };
        let mut adaptive = AdaptiveBitrate::new(0, None, start, feedback);
        let mut target = adaptive.update_target(start, feedback, 0);
        for tick in 1..=100 {
            target = adaptive.update_target(start + SAMPLE_PERIOD * tick, feedback, target);
        }
        // No queue, delay or loss: the estimate may be limited by our own offered load.
        assert!(target > 100_000_000);
        feedback.blocked_writes += 1;
        feedback.delay_samples += 1;
        assert_eq!(
            adaptive.update_target(start + SAMPLE_PERIOD * 101, feedback, 60_000_000),
            24_000_000
        );
        feedback.bandwidth_estimate_bps = Some(2_000_000);
        assert_eq!(
            adaptive.update_target(start + SAMPLE_PERIOD * 101, feedback, 4_000_000),
            1_600_000
        );
    }

    pub fn leaving_viewers_restore_the_floor_on_a_fixed_rate_software_session() -> anyhow::Result<()>
    {
        use crate::media::video::{EncodedVideoPacket, encoder_options::EncoderMode};
        use moq_video::{Frame, I420, Size, Surface};

        let stats = StreamStatistics::default();
        let group = VideoEgressFeedback {
            viewers: 4,
            ..Default::default()
        };
        let mut adaptive = AdaptiveBitrate::new(8, Some(16), Instant::now(), group);
        let open = |rate| VideoEncoder::with_mode(640, 360, 60, rate, EncoderMode::Software);
        let mut encoder = open(adaptive.prepare_encoder(&stats, group))?;
        let size = Size::new(640, 360);
        let surface = Surface::I420(I420::new(size, vec![128; I420::len(size)?])?);
        let mut frame = Frame::new(surface, moq_net::Timestamp::from_micros(0)?);
        let first = EncodedVideoPacket::parse(encoder.encode(&frame)?.remove(0))?;
        // Simulate a session that declined an earlier live rate adjustment.
        adaptive.can_adjust = false;
        adaptive.codec_limit_bps = Some(2_000_000);
        adaptive.adjust_encoder(
            &mut encoder,
            &stats,
            VideoEgressFeedback {
                viewers: 1,
                ..group
            },
            open,
        )?;
        assert_eq!(
            stats.target_bits_per_second.load(Ordering::Relaxed),
            8_000_000
        );
        frame.timestamp = moq_net::Timestamp::from_micros(16_667)?;
        let next = EncodedVideoPacket::parse(encoder.encode(&frame)?.remove(0))?;
        assert_ne!(first.session, next.session);
        assert!(next.keyframe);
        Ok(())
    }

    pub fn automatic_encoder_keeps_adapting_when_software_requires_a_new_session()
    -> anyhow::Result<()> {
        use crate::media::video::{EncodedVideoPacket, encoder_options::EncoderMode};
        use moq_video::{Frame, I420, Size, Surface};

        let feedback = VideoEgressFeedback {
            viewers: 1,
            ..Default::default()
        };
        let stats = StreamStatistics::default();
        let mut adaptive = AdaptiveBitrate::new(0, None, Instant::now(), feedback);
        let open = |rate| VideoEncoder::with_mode(640, 360, 60, rate, EncoderMode::Software);
        let mut encoder = open(1_000_000)?;
        let size = Size::new(640, 360);
        let surface = Surface::I420(I420::new(size, vec![128; I420::len(size)?])?);
        let mut frame = Frame::new(surface, moq_net::Timestamp::from_micros(0)?);
        let first = EncodedVideoPacket::parse(encoder.encode(&frame)?.remove(0))?;
        adaptive.record_encoder_bitrate(&stats, 1_000_000);
        adaptive.adjust_encoder(&mut encoder, &stats, feedback, open)?;
        frame.timestamp = moq_net::Timestamp::from_micros(16_667)?;
        let next = EncodedVideoPacket::parse(encoder.encode(&frame)?.remove(0))?;
        assert_ne!(first.session, next.session);
        assert!(next.keyframe);
        assert_eq!(
            stats.target_bits_per_second.load(Ordering::Relaxed),
            CAUTIOUS_STARTUP_BITS_PER_SECOND
        );
        assert!(adaptive.probing_capacity);
        let limited = VideoEgressFeedback {
            viewers: 2,
            ..feedback
        };
        adaptive.adjust_encoder(&mut encoder, &stats, limited, |_| {
            anyhow::bail!("lower bitrate should apply live")
        })?;
        assert_eq!(
            stats.target_bits_per_second.load(Ordering::Relaxed),
            CAUTIOUS_STARTUP_BITS_PER_SECOND / 2
        );

        // Drive the real software reopen path with synthetic sample times.
        // Confirming good bandwidth must not make it slower than an unknown link.
        for (estimate, expected) in [(None, 2_929_687), (Some(5_000_000), 3_125_000)] {
            let start = Instant::now();
            let path = VideoEgressFeedback {
                bandwidth_estimate_bps: estimate,
                ..feedback
            };
            let mut automatic = AdaptiveBitrate::new(0, None, start, path);
            let mut rate = automatic.prepare_encoder(&stats, path);
            let mut encoder = open(rate)?;
            for tick in 1..=12 {
                frame.timestamp = moq_net::Timestamp::from_micros(u64::from(tick) * 16_667)?;
                let _ = encoder.encode(&frame)?;
                rate = automatic.update_target(start + SAMPLE_PERIOD * tick, path, rate);
                automatic.adjust_encoder(&mut encoder, &stats, path, open)?;
                assert_eq!(automatic.encoder_bits_per_second, rate);
            }
            assert_eq!(rate, expected);
            assert!(!automatic.probing_capacity);
        }
        Ok(())
    }

    pub fn a_clear_path_ramps_up_to_the_configured_maximum() {
        let start = Instant::now();
        let feedback = VideoEgressFeedback {
            viewers: 2,
            ..Default::default()
        };
        let mut adaptive = AdaptiveBitrate::new(0, Some(5), start, feedback);
        let sample_at = |sample| start + SAMPLE_PERIOD * sample;
        for sample in 1..4 {
            assert_eq!(
                adaptive.update_target(sample_at(sample), feedback, 0),
                1_250_000
            );
        }
        assert_eq!(adaptive.update_target(sample_at(4), feedback, 0), 1_562_500);
        for sample in 5..16 {
            adaptive.update_target(sample_at(sample), feedback, 0);
        }
        assert_eq!(
            adaptive.update_target(sample_at(16), feedback, 0),
            2_500_000
        );
        assert_eq!(
            adaptive.update_target(sample_at(16), VideoEgressFeedback::default(), 0),
            5_000_000
        );
        assert_eq!(
            adaptive.update_target(sample_at(17), feedback, 0),
            1_250_000
        );
    }

    pub fn delay_and_loss_reduce_video_before_recovery_on_a_clear_path() {
        for (rising_delay, last_pressure_sample) in [(true, 2), (false, 1)] {
            let start = Instant::now();
            let mut feedback = VideoEgressFeedback {
                viewers: 2,
                ..Default::default()
            };
            let mut adaptive = AdaptiveBitrate::new(0, Some(5), start, feedback);
            let sample_at = |sample| start + SAMPLE_PERIOD * sample;
            let recovery_sample = last_pressure_sample + 20;
            for sample in 1..recovery_sample {
                if sample <= last_pressure_sample {
                    feedback.delay_samples += u64::from(rising_delay);
                    feedback.loss_samples += u64::from(!rising_delay);
                }
                assert_eq!(
                    adaptive.update_target(sample_at(sample), feedback, 0),
                    833_333,
                    "sample {sample}, rising delay: {rising_delay}"
                );
            }
            assert_eq!(
                adaptive.update_target(sample_at(recovery_sample), feedback, 0),
                916_666,
                "recovery after rising delay: {rising_delay}"
            );

            if rising_delay {
                for sample in recovery_sample + 1..36 {
                    feedback.delay_samples += 1;
                    adaptive.update_target(sample_at(sample), feedback, 0);
                }
                assert_eq!(adaptive.update_target(sample_at(36), feedback, 0), 500_000);
            }
        }
    }

    pub fn high_latency_starts_cautiously_then_the_fast_path_recovers() {
        let start = Instant::now();
        let mut feedback = VideoEgressFeedback {
            viewers: 2,
            ..Default::default()
        };
        let mut adaptive = AdaptiveBitrate::new(0, Some(5), start, feedback);
        feedback.high_latency_path_active = true;
        let sample_at = |sample| start + SAMPLE_PERIOD * sample;
        for sample in 1..12 {
            assert_eq!(
                adaptive.update_target(sample_at(sample), feedback, 0),
                750_000
            );
        }
        assert_eq!(adaptive.update_target(sample_at(12), feedback, 0), 937_500);
        feedback.high_latency_path_active = false;
        for sample in 13..16 {
            assert_eq!(
                adaptive.update_target(sample_at(sample), feedback, 0),
                937_500
            );
        }
        assert_eq!(
            adaptive.update_target(sample_at(16), feedback, 0),
            1_171_875
        );
    }

    pub fn a_known_slow_path_sets_the_initial_video_budget() {
        let now = Instant::now();
        let mut feedback = VideoEgressFeedback {
            viewers: 2,
            high_latency_path_active: true,
            ..Default::default()
        };
        let mut adaptive = AdaptiveBitrate::new(0, Some(5), now, feedback);
        assert_eq!(adaptive.update_target(now, feedback, 0), 750_000);
        feedback.viewers = 0;
        assert_eq!(
            adaptive.update_target(now + SAMPLE_PERIOD, feedback, 0),
            5_000_000
        );
        feedback.viewers = 2;
        assert_eq!(
            adaptive.update_target(now + SAMPLE_PERIOD, feedback, 0),
            750_000
        );
    }

    pub fn resetting_samples_applies_new_high_latency_without_restarting_a_known_path() {
        let start = Instant::now();
        let mut feedback = VideoEgressFeedback {
            viewers: 4,
            local_preview: true,
            audience_epoch: 1,
            ..Default::default()
        };
        let mut session = AdaptiveBitrate::new(0, None, start, feedback);
        session.total_bits_per_second = 60_000_000;
        feedback.viewers = 1;
        feedback.keyframe_request += 1;
        session.reset_samples(start, feedback);
        assert_eq!(session.update_target(start, feedback, 0), 15_000_000);
        feedback.audience_epoch += 1;
        feedback.bandwidth_estimate_bps = Some(20_000_000);
        session.reset_samples(start, feedback);
        assert_eq!(
            session.update_target(start, feedback, 0),
            CAUTIOUS_STARTUP_BITS_PER_SECOND
        );
        session.total_bits_per_second = 60_000_000;
        feedback.audience_epoch += 1;
        assert_eq!(
            session.update_target(start, feedback, 0),
            CAUTIOUS_STARTUP_BITS_PER_SECOND
        );

        for (minimum, limit, expected) in [
            (0, None, 1_500_000),
            (0, Some(80), 2_500_000),
            (40, Some(80), 40_000_000),
        ] {
            let previous = VideoEgressFeedback {
                viewers: 4,
                ..Default::default()
            };
            let mut session = AdaptiveBitrate::new(minimum, limit, Instant::now(), previous);
            let statistics = StreamStatistics::default();
            session.total_bits_per_second = 60_000_000;
            session.probing_capacity = false;
            assert_eq!(session.prepare_encoder(&statistics, previous), 15_000_000);
            session.pause(&statistics);
            assert_eq!(statistics.target_bits_per_second.load(Ordering::Relaxed), 0);
            let next = VideoEgressFeedback {
                viewers: 1,
                ..Default::default()
            };
            session.reset_samples(Instant::now(), next);
            assert_eq!(session.prepare_encoder(&statistics, next), expected);
            assert!(session.probing_capacity);
        }

        let start = Instant::now();
        let mut feedback = VideoEgressFeedback {
            viewers: 2,
            ..Default::default()
        };
        let mut adaptive = AdaptiveBitrate::new(0, Some(5), start, feedback);
        assert_eq!(adaptive.update_target(start, feedback, 0), 1_250_000);
        feedback.high_latency_path_active = true;
        let reset = start + SAMPLE_PERIOD;
        adaptive.reset_samples(reset, feedback);
        assert_eq!(adaptive.update_target(reset, feedback, 0), 750_000);
        for sample in 1..=u32::from(HIGH_LATENCY_STARTUP_CLEAR_SAMPLES) {
            adaptive.update_target(reset + SAMPLE_PERIOD * sample, feedback, 0);
        }
        let later = reset + SAMPLE_PERIOD * u32::from(HIGH_LATENCY_STARTUP_CLEAR_SAMPLES);
        adaptive.reset_samples(later, feedback);
        assert_eq!(adaptive.update_target(later, feedback, 0), 937_500);
    }

    pub fn write_pressure_must_be_consecutive_and_sample_gaps_break_the_streak() {
        let start = Instant::now();
        let mut feedback = VideoEgressFeedback {
            viewers: 1,
            ..Default::default()
        };
        let mut adaptive = AdaptiveBitrate::new(0, Some(8), start, feedback);
        let sample_at = |sample| start + SAMPLE_PERIOD * sample;
        feedback.blocked_writes = 1;
        assert_eq!(adaptive.update_target(sample_at(1), feedback, 0), 2_500_000);
        feedback.blocked_writes = 5;
        assert_eq!(
            adaptive.update_target(sample_at(10), feedback, 0),
            2_500_000
        );
        feedback.blocked_writes = 6;
        assert_eq!(
            adaptive.update_target(sample_at(11), feedback, 0),
            1_875_000
        );
    }
}
