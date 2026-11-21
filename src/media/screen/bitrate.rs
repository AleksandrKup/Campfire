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
const HEADROOM_HOLD: Duration = Duration::from_secs(5);
const CLEAR_SAMPLES: u8 = 20;
const STARTUP_CLEAR_SAMPLES: u8 = 4;
const HIGH_LATENCY_STARTUP_CLEAR_SAMPLES: u8 = 12;
const MINIMUM_BITS_PER_SECOND: u64 = 1_000_000;
const STARTUP_BITS_PER_SECOND: u64 = 2_500_000;
const HIGH_LATENCY_STARTUP_BITS_PER_SECOND: u64 = 1_500_000;

pub(super) struct AdaptiveBitrate {
    manual_limit_bps: Option<u64>,
    total_bits_per_second: u64,
    encoder_bits_per_second: u64,
    codec_limit_bps: Option<u64>,
    last_sample: Instant,
    last_reduction: Option<Instant>,
    last_feedback: VideoEgressFeedback,
    blocked_samples: u8,
    clear_samples: u8,
    probing_capacity: bool,
    can_adjust: bool,
}

impl AdaptiveBitrate {
    pub(super) fn new(
        limit_mbps: Option<u32>,
        now: Instant,
        feedback: VideoEgressFeedback,
    ) -> Self {
        let manual_limit_bps = limit_mbps.map(|limit| u64::from(limit) * 1_000_000);
        Self {
            manual_limit_bps,
            total_bits_per_second: startup_bitrate(manual_limit_bps, feedback),
            encoder_bits_per_second: 0,
            codec_limit_bps: None,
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
        if !self.can_adjust {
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
            if self.manual_limit_bps.is_some() {
                self.can_adjust = false;
                statistics
                    .bitrate_adjustment_unavailable
                    .store(true, Ordering::Relaxed);
                return Ok(());
            }
            // Some encoders only accept increases up to their opening bitrate.
            // The replacement begins a new decodable session with a keyframe.
            match reopen(target) {
                Ok(replacement) => *encoder = replacement,
                Err(error) if target > self.encoder_bits_per_second => {
                    eprintln!("video encoder declined higher bitrate: {error:#}");
                    self.codec_limit_bps = Some(self.encoder_bits_per_second);
                    return Ok(());
                }
                Err(error) => return Err(error),
            }
            self.probing_capacity = false;
            self.clear_samples = 0;
        }
        self.record_encoder_bitrate(statistics, target);
        Ok(())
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
        if feedback.viewers == 0 {
            self.total_bits_per_second = startup_bitrate(self.manual_limit_bps, feedback);
            self.probing_capacity = true;
            self.last_reduction = None;
            self.reset_samples(now, feedback);
            return self
                .manual_limit_bps
                .unwrap_or(self.total_bits_per_second)
                .min(self.codec_limit_bps.unwrap_or(u64::MAX));
        }
        let viewers = feedback.viewers as u64;
        if self.manual_limit_bps.is_none() && self.last_feedback.viewers > feedback.viewers {
            // Leaving viewers free upload capacity; probe it before raising a remaining stream.
            self.total_bits_per_second = (self.total_bits_per_second
                / self.last_feedback.viewers as u64)
                .saturating_mul(viewers);
            self.clear_samples = 0;
        }
        self.last_feedback.viewers = feedback.viewers;
        if now.saturating_duration_since(self.last_sample) >= SAMPLE_PERIOD {
            self.update_budget(now, feedback, encoded_bps.saturating_mul(viewers));
        }
        // Both supported encoders accept a 32-bit bitrate. This bounds the codec's
        // input per viewer, while the total budget remains shared across the uplink.
        let mut per_viewer_limit = self.codec_limit_bps.unwrap_or(i32::MAX as u64);
        // A delivery estimate on an idle/clean path can reflect only what the app
        // offered. Hold a margin after pressure, then resume small demand-driven probes.
        // A configured maximum is still a ceiling: after actual pressure the
        // measured path needs the same voice headroom in either bitrate mode.
        if self
            .last_reduction
            .is_some_and(|last| now.saturating_duration_since(last) <= HEADROOM_HOLD)
            && let Some(estimate) = feedback.bandwidth_estimate_bps
        {
            per_viewer_limit =
                per_viewer_limit.min(estimate.saturating_sub(estimate.div_ceil(5)).max(1));
        }
        self.total_bits_per_second = self
            .total_bits_per_second
            .min(per_viewer_limit.saturating_mul(viewers));
        (self.total_bits_per_second / viewers).max(1)
    }

    fn update_budget(&mut self, now: Instant, feedback: VideoEgressFeedback, offered_bps: u64) {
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
                // A static scene may use only a fraction of the target. Back off
                // from the traffic actually competing with voice if it is lower.
                let loaded = if offered_bps > 0 {
                    self.total_bits_per_second.min(offered_bps)
                } else {
                    self.total_bits_per_second
                };
                let reduced = loaded - loaded.div_ceil(if congested { 3 } else { 4 });
                let minimum = if self.manual_limit_bps.is_some() {
                    MINIMUM_BITS_PER_SECOND
                } else {
                    1
                };
                self.total_bits_per_second = reduced.max(minimum).min(self.total_bits_per_second);
            }
        } else {
            self.blocked_samples = 0;
            if self.manual_limit_bps.is_none() && offered_bps < self.total_bits_per_second / 2 {
                self.clear_samples = 0;
                return;
            }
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
                self.total_bits_per_second = self.total_bits_per_second.saturating_add(recovery);
                if let Some(limit) = self.manual_limit_bps {
                    self.total_bits_per_second = self.total_bits_per_second.min(limit);
                }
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

fn startup_bitrate(manual_limit_bps: Option<u64>, feedback: VideoEgressFeedback) -> u64 {
    let startup_bits_per_second = if feedback.high_latency_path_active {
        HIGH_LATENCY_STARTUP_BITS_PER_SECOND
    } else {
        STARTUP_BITS_PER_SECOND
    };
    manual_limit_bps.map_or(startup_bits_per_second, |limit| {
        limit.min(startup_bits_per_second)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    #[ignore = "Requires Windows hardware H.264 encoder and decoder; synthetic frames only"]
    fn manual_headroom_is_applied_to_a_running_hardware_4k_encoder() -> anyhow::Result<()> {
        use crate::media::video::{EncodedVideoPacket, VideoDecoder};
        use moq_video::{Frame, I420, Size, Surface};

        let feedback = VideoEgressFeedback {
            viewers: 1,
            ..Default::default()
        };
        let statistics = StreamStatistics::default();
        let mut adaptive = AdaptiveBitrate::new(Some(40), Instant::now() - SAMPLE_PERIOD, feedback);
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

    #[test]
    fn manual_limit_reduces_from_the_actual_load_when_a_static_scene_is_congested() {
        let start = Instant::now();
        let mut feedback = VideoEgressFeedback {
            viewers: 1,
            ..Default::default()
        };
        let mut adaptive = AdaptiveBitrate::new(Some(40), start, feedback);
        for sample in 1..=80 {
            adaptive.update_target(start + SAMPLE_PERIOD * sample, feedback, 0);
        }
        assert_eq!(adaptive.total_bits_per_second, 40_000_000);

        feedback.delay_samples += 1;
        let reduced = adaptive.update_target(start + SAMPLE_PERIOD * 81, feedback, 4_000_000);
        assert_eq!(
            reduced, 2_666_666,
            "a 40 Mbps ceiling must not keep congested 4 Mbps traffic above its actual load"
        );
    }

    #[test]
    fn manual_limit_reserves_measured_headroom_after_pressure_then_resumes_probing() {
        let start = Instant::now();
        let mut feedback = VideoEgressFeedback {
            viewers: 1,
            bandwidth_estimate_bps: Some(2_000_000),
            ..Default::default()
        };
        let mut adaptive = AdaptiveBitrate::new(Some(40), start, feedback);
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

    #[test]
    fn manual_limit_headroom_can_fit_a_path_below_the_reduction_floor() {
        let start = Instant::now();
        let mut feedback = VideoEgressFeedback {
            viewers: 1,
            bandwidth_estimate_bps: Some(500_000),
            ..Default::default()
        };
        let mut adaptive = AdaptiveBitrate::new(Some(40), start, feedback);
        assert_eq!(adaptive.update_target(start, feedback, 0), 2_500_000);
        feedback.delay_samples += 1;
        assert_eq!(
            adaptive.update_target(start + SAMPLE_PERIOD, feedback, 0),
            400_000,
            "the reduction floor must not override the slower measured path after pressure"
        );
    }

    #[test]
    fn viewer_changes_apply_immediately_even_below_one_megabit_per_viewer() {
        let now = Instant::now();
        let mut feedback = VideoEgressFeedback::default();
        let mut adaptive = AdaptiveBitrate::new(Some(4), now, feedback);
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

    #[test]
    fn automatic_rate_uses_demand_and_shares_the_budget_above_100_mbps() {
        let start = Instant::now();
        let mut feedback = VideoEgressFeedback {
            viewers: 3,
            ..Default::default()
        };
        let mut adaptive = AdaptiveBitrate::new(None, start, feedback);
        let mut target = adaptive.update_target(start, feedback, 0);
        for tick in 1..=100 {
            assert_eq!(
                adaptive.update_target(start + SAMPLE_PERIOD * tick, feedback, 1000),
                target
            );
        }
        for tick in 101..=200 {
            target = adaptive.update_target(start + SAMPLE_PERIOD * tick, feedback, target);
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
            adaptive.update_target(start + SAMPLE_PERIOD * 202, feedback, 36_000_000) <= 24_000_000
        );
        feedback.viewers = 0;
        assert_eq!(
            adaptive.update_target(start + SAMPLE_PERIOD * 203, feedback, target),
            STARTUP_BITS_PER_SECOND
        );
    }

    #[test]
    fn automatic_rate_leaves_space_on_the_slowest_measured_path() {
        let start = Instant::now();
        let mut feedback = VideoEgressFeedback {
            viewers: 2,
            bandwidth_estimate_bps: Some(30_000_000),
            ..Default::default()
        };
        let mut adaptive = AdaptiveBitrate::new(None, start, feedback);
        let mut target = adaptive.update_target(start, feedback, 0);
        for tick in 1..=100 {
            target = adaptive.update_target(start + SAMPLE_PERIOD * tick, feedback, target);
        }
        // No queue, delay or loss: the estimate may be limited by our own offered load.
        assert!(target > 100_000_000);
        feedback.blocked_writes += 1;
        feedback.delay_samples += 1;
        assert_eq!(
            adaptive.update_target(start + SAMPLE_PERIOD * 101, feedback, target),
            24_000_000
        );
        feedback.bandwidth_estimate_bps = Some(2_000_000);
        assert_eq!(
            adaptive.update_target(start + SAMPLE_PERIOD * 101, feedback, target),
            1_600_000
        );
    }

    #[test]
    fn automatic_encoder_keeps_adapting_when_software_requires_a_new_session() -> anyhow::Result<()>
    {
        use crate::media::video::{EncodedVideoPacket, encoder_options::EncoderMode};
        use moq_video::{Frame, I420, Size, Surface};

        let feedback = VideoEgressFeedback {
            viewers: 1,
            ..Default::default()
        };
        let stats = StreamStatistics::default();
        let mut adaptive = AdaptiveBitrate::new(None, Instant::now(), feedback);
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
            STARTUP_BITS_PER_SECOND
        );
        let limited = VideoEgressFeedback {
            viewers: 2,
            ..feedback
        };
        adaptive.adjust_encoder(&mut encoder, &stats, limited, |_| {
            anyhow::bail!("lower bitrate should apply live")
        })?;
        assert_eq!(
            stats.target_bits_per_second.load(Ordering::Relaxed),
            STARTUP_BITS_PER_SECOND / 2
        );
        Ok(())
    }

    #[test]
    fn a_clear_path_ramps_up_to_the_configured_maximum() {
        let start = Instant::now();
        let feedback = VideoEgressFeedback {
            viewers: 2,
            ..Default::default()
        };
        let mut adaptive = AdaptiveBitrate::new(Some(5), start, feedback);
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

    #[test]
    fn rising_delay_cuts_the_total_without_waiting_for_write_pressure() {
        let start = Instant::now();
        let mut feedback = VideoEgressFeedback {
            viewers: 2,
            ..Default::default()
        };
        let mut adaptive = AdaptiveBitrate::new(Some(5), start, feedback);
        let sample_at = |sample| start + SAMPLE_PERIOD * sample;
        feedback.delay_samples = 1;
        assert_eq!(adaptive.update_target(sample_at(1), feedback, 0), 833_333);
        feedback.delay_samples += 1;
        assert_eq!(adaptive.update_target(sample_at(2), feedback, 0), 833_333);
        for sample in 3..22 {
            assert_eq!(
                adaptive.update_target(sample_at(sample), feedback, 0),
                833_333
            );
        }
        assert_eq!(adaptive.update_target(sample_at(22), feedback, 0), 916_666);
        for sample in 23..36 {
            feedback.delay_samples += 1;
            adaptive.update_target(sample_at(sample), feedback, 0);
        }
        assert_eq!(adaptive.update_target(sample_at(36), feedback, 0), 500_000);
    }

    #[test]
    fn loss_limits_video_until_a_clear_path_allows_recovery() {
        let start = Instant::now();
        let mut feedback = VideoEgressFeedback {
            viewers: 2,
            ..Default::default()
        };
        let mut adaptive = AdaptiveBitrate::new(Some(5), start, feedback);
        feedback.loss_samples += 1;
        assert_eq!(
            adaptive.update_target(start + SAMPLE_PERIOD, feedback, 0),
            833_333
        );
        for sample in 2..21 {
            assert_eq!(
                adaptive.update_target(start + SAMPLE_PERIOD * sample, feedback, 0),
                833_333
            );
        }
        assert_eq!(
            adaptive.update_target(start + SAMPLE_PERIOD * 21, feedback, 0),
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
        let mut adaptive = AdaptiveBitrate::new(Some(5), start, feedback);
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

    #[test]
    fn a_known_slow_path_sets_the_initial_video_budget() {
        let now = Instant::now();
        let mut feedback = VideoEgressFeedback {
            viewers: 2,
            high_latency_path_active: true,
            ..Default::default()
        };
        let mut adaptive = AdaptiveBitrate::new(Some(5), now, feedback);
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

    #[test]
    fn resetting_samples_applies_new_high_latency_without_restarting_a_known_path() {
        let start = Instant::now();
        let mut feedback = VideoEgressFeedback {
            viewers: 2,
            ..Default::default()
        };
        let mut adaptive = AdaptiveBitrate::new(Some(5), start, feedback);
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

    #[test]
    fn write_pressure_must_be_consecutive_and_sample_gaps_break_the_streak() {
        let start = Instant::now();
        let mut feedback = VideoEgressFeedback {
            viewers: 1,
            ..Default::default()
        };
        let mut adaptive = AdaptiveBitrate::new(Some(8), start, feedback);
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
