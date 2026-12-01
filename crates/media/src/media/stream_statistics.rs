use campfire_application::media_statistics::{
    PlaybackDetails, PlaybackSample, SourceDetails, SourceRates, VideoDropCounts, VideoStatistics,
    VideoSummary,
};
use std::{
    sync::{
        Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};
mod live;
use campfire_application::media_statistics::{RecentPresentation, SourceStages};
use live::{DurationAverage, PresentationHistory};

struct RateMeter {
    started: Instant,
    frames: u64,
    bytes: u64,
    packets: u64,
    draws: u64,
    last_draw: Option<(u64, Instant)>,
    packet_rate: u64,
    draw_rate: u64,
    last_frame: Option<Instant>,
    last_packet: Option<Instant>,
    frames_per_second: u64,
    bits_per_second: u64,
    presentation: PresentationHistory,
}
impl Default for RateMeter {
    fn default() -> Self {
        Self {
            started: Instant::now(),
            frames: 0,
            bytes: 0,
            packets: 0,
            draws: 0,
            last_draw: None,
            packet_rate: 0,
            draw_rate: 0,
            last_frame: None,
            last_packet: None,
            frames_per_second: 0,
            bits_per_second: 0,
            presentation: PresentationHistory::default(),
        }
    }
}
impl RateMeter {
    fn record(&mut self, frames: u64, bytes: u64, now: Instant) {
        self.frames += frames;
        self.bytes += bytes;
        if frames > 0 {
            self.last_frame = Some(now);
        }
        if bytes > 0 {
            self.packets += 1;
            self.last_packet = Some(now);
        }
        let elapsed = now.saturating_duration_since(self.started);
        if elapsed >= Duration::from_secs(1) {
            self.packet_rate = (self.packets as f64 / elapsed.as_secs_f64()).round() as u64;
            self.draw_rate = (self.draws as f64 / elapsed.as_secs_f64()).round() as u64;
            self.draws = 0;
            self.packets = 0;
            self.frames_per_second = (self.frames as f64 / elapsed.as_secs_f64()).round() as u64;
            self.bits_per_second = (self.bytes as f64 * 8.0 / elapsed.as_secs_f64()).round() as u64;
            self.frames = 0;
            self.bytes = 0;
            self.started = now;
        }
        if self
            .last_frame
            .is_none_or(|time| now.saturating_duration_since(time) > Duration::from_millis(1500))
        {
            self.frames_per_second = 0;
        }
        if self
            .last_packet
            .is_none_or(|time| now.saturating_duration_since(time) > Duration::from_millis(1500))
        {
            self.bits_per_second = 0;
            self.packet_rate = 0;
        }
        if self.last_draw.is_none_or(|(_, time)| {
            now.saturating_duration_since(time) > Duration::from_millis(1500)
        }) {
            self.draw_rate = 0;
        }
    }

    fn draw(&mut self, id: u64, now: Instant) {
        if self.last_draw.is_none_or(|(previous, _)| id > previous) {
            if let Some((_, previous)) = self.last_draw {
                let gap = now.saturating_duration_since(previous).as_millis() as u64;
                self.presentation.record(now, 0, gap);
            }
            self.last_draw = Some((id, now));
            self.draws += 1;
        }
    }
}

#[derive(Default)]
pub struct StreamStatistics {
    pub frames: AtomicU64,
    pub frames_per_second: AtomicU64,
    pub(crate) captured_frames_per_second: AtomicU64,
    pub width: AtomicU64,
    pub height: AtomicU64,
    pub(crate) target_bits_per_second: AtomicU64,
    pub(crate) bitrate_adjustment_unavailable: AtomicBool,
    bytes: AtomicU64,
    bits_per_second: AtomicU64,
    pub queue_skipped: AtomicU64,
    pub late_skipped: AtomicU64,
    pub keyframe_skipped: AtomicU64,
    pub decode_errors: AtomicU64,
    pub presentation_skipped: AtomicU64,
    meter: Mutex<RateMeter>,
    capture_meter: Mutex<RateMeter>,
    encoder: Mutex<Option<String>>,
    capture_wait: Mutex<DurationAverage>,
    encode: Mutex<DurationAverage>,
    enqueue: Mutex<DurationAverage>,
    child_stages: Mutex<Option<(Instant, SourceStages)>>,
}
impl StreamStatistics {
    pub(crate) fn record_capture_wait(&self, elapsed: Duration) {
        self.capture_wait
            .lock()
            .unwrap()
            .record(elapsed, Instant::now());
    }

    pub(crate) fn record_encode_time(&self, elapsed: Duration) {
        self.encode.lock().unwrap().record(elapsed, Instant::now());
    }

    pub(crate) fn record_enqueue_wait(&self, elapsed: Duration) {
        self.enqueue.lock().unwrap().record(elapsed, Instant::now());
    }

    pub(crate) fn set_child_stages(&self, stages: SourceStages) {
        *self.child_stages.lock().unwrap() = Some((Instant::now(), stages));
    }

    pub(crate) fn source_stages(&self) -> SourceStages {
        let now = Instant::now();
        let child = self
            .child_stages
            .lock()
            .unwrap()
            .filter(|(updated, _)| {
                now.saturating_duration_since(*updated) <= Duration::from_secs(2)
            })
            .map_or_else(SourceStages::default, |(_, stages)| stages);
        let enqueue = self.enqueue.lock().unwrap().read(now);
        SourceStages {
            capture_wait_us: child
                .capture_wait_us
                .or_else(|| self.capture_wait.lock().unwrap().read(now)),
            encode_us: child
                .encode_us
                .or_else(|| self.encode.lock().unwrap().read(now)),
            enqueue_wait_us: match (child.enqueue_wait_us, enqueue) {
                (Some(child), Some(parent)) => Some(child.saturating_add(parent)),
                (child, parent) => child.or(parent),
            },
        }
    }

    pub(crate) fn record_presentation_skip(&self, count: usize) {
        if count != 0 {
            let count = count as u64;
            self.presentation_skipped
                .fetch_add(count, Ordering::Relaxed);
            self.meter
                .lock()
                .unwrap()
                .presentation
                .record(Instant::now(), count, 0);
        }
    }

    pub(crate) fn recent_presentation(&self) -> RecentPresentation {
        self.meter.lock().unwrap().presentation.read(Instant::now())
    }

    pub(crate) fn record_draw(&self, id: u64) {
        self.meter.lock().unwrap().draw(id, Instant::now());
    }
    pub(crate) fn measured_frames_per_second(&self) -> u64 {
        self.record(0, 0);
        self.frames_per_second.load(Ordering::Relaxed)
    }
    pub(crate) fn record_capture(&self) {
        self.capture_meter
            .lock()
            .unwrap()
            .record(1, 0, Instant::now());
    }
    pub(crate) fn capture_rate(&self) -> u64 {
        let mut meter = self.capture_meter.lock().unwrap();
        meter.record(0, 0, Instant::now());
        meter.frames_per_second
    }
    pub(crate) fn set_encoder(&self, name: &str) {
        *self.encoder.lock().unwrap() = Some(name.to_owned());
    }

    pub(crate) fn encoder_name(&self) -> Option<String> {
        self.encoder.lock().unwrap().clone()
    }
    fn record(&self, frames: u64, bytes: u64) {
        let mut meter = self.meter.lock().unwrap();
        meter.record(frames, bytes, Instant::now());
        self.frames_per_second
            .store(meter.frames_per_second, Ordering::Relaxed);
        self.bits_per_second
            .store(meter.bits_per_second, Ordering::Relaxed);
    }
    pub(crate) fn measured_bits_per_second(&self) -> u64 {
        self.record(0, 0);
        self.bits_per_second.load(Ordering::Relaxed)
    }
    pub fn record_packet(&self, length: usize) {
        self.bytes.fetch_add(length as u64, Ordering::Relaxed);
        self.record(0, length as u64);
    }
    pub fn record_frame(&self, width: u32, height: u32) {
        self.width.store(width.into(), Ordering::Relaxed);
        self.height.store(height.into(), Ordering::Relaxed);
        self.frames.fetch_add(1, Ordering::Relaxed);
        self.record(1, 0);
    }
}

impl VideoStatistics for StreamStatistics {
    fn summary(&self) -> VideoSummary {
        self.record(0, 0);
        VideoSummary {
            width: self.width.load(Ordering::Relaxed),
            height: self.height.load(Ordering::Relaxed),
            frames_per_second: self.frames_per_second.load(Ordering::Relaxed),
            bits_per_second: self.measured_bits_per_second(),
        }
    }

    fn playback_drops(&self) -> VideoDropCounts {
        VideoDropCounts {
            queue_full: self.queue_skipped.load(Ordering::Relaxed),
            late: self.late_skipped.load(Ordering::Relaxed),
            waiting_keyframe: self.keyframe_skipped.load(Ordering::Relaxed),
            decode_errors: self.decode_errors.load(Ordering::Relaxed),
            before_present: self.presentation_skipped.load(Ordering::Relaxed),
        }
    }

    fn playback_sample(&self) -> PlaybackSample {
        let (received_fps, decoded_fps, presented_fps, received_kbps) = {
            let mut meter = self.meter.lock().unwrap();
            meter.record(0, 0, Instant::now());
            (
                meter.packet_rate.min(u16::MAX.into()) as u16,
                meter.frames_per_second.min(u16::MAX.into()) as u16,
                meter.draw_rate.min(u16::MAX.into()) as u16,
                (meter.bits_per_second / 1_000).min(u32::MAX.into()) as u32,
            )
        };
        PlaybackSample {
            received_fps,
            decoded_fps,
            presented_fps,
            received_kbps,
            dropped: self.playback_drops(),
            recent: Some(self.recent_presentation()),
        }
    }

    fn playback_details(&self) -> PlaybackDetails {
        let summary = self.summary();
        let meter = self.meter.lock().unwrap();
        PlaybackDetails {
            summary,
            received_fps: meter.packet_rate,
            decoded_fps: meter.frames_per_second,
            presented_fps: meter.draw_rate,
            frames: self.frames.load(Ordering::Relaxed),
            bytes: self.bytes.load(Ordering::Relaxed),
            dropped: self.playback_drops(),
        }
    }

    fn source_rates(&self) -> SourceRates {
        // Read the cached bitrate before advancing the rate window for the frame count.
        SourceRates {
            target_bps: self.target_bits_per_second.load(Ordering::Relaxed),
            encoded_bps: self.measured_bits_per_second(),
            encoded_fps: self.measured_frames_per_second(),
            captured_fps: Some(self.captured_frames_per_second.load(Ordering::Relaxed)),
            stages: self.source_stages(),
        }
    }

    fn source_details(&self) -> SourceDetails {
        let target_bps = self.target_bits_per_second.load(Ordering::Relaxed);
        let bitrate_adjustment_unavailable =
            self.bitrate_adjustment_unavailable.load(Ordering::Relaxed);
        let encoder = self.encoder_name();
        SourceDetails {
            summary: self.summary(),
            encoder,
            target_bps,
            bitrate_adjustment_unavailable,
            frames: self.frames.load(Ordering::Relaxed),
            bytes: self.bytes.load(Ordering::Relaxed),
        }
    }

    fn encoded_fps(&self) -> u64 {
        self.measured_frames_per_second()
    }

    fn encoder_name(&self) -> Option<String> {
        self.encoder_name()
    }
}

#[cfg(feature = "test-support")]
pub(crate) mod tests {
    use super::*;
    pub fn stage_rates_separate_packet_arrival_decoding_and_distinct_draws() {
        let mut meter = RateMeter::default();
        let start = meter.started;
        for packet in 1..=60 {
            let now = start + Duration::from_millis(packet * 15);
            meter.record(u64::from(packet <= 37), 100, now);
            if packet <= 30 {
                meter.draw(packet, now);
                meter.draw(packet, now);
            }
        }
        meter.record(0, 0, start + Duration::from_secs(1));
        assert_eq!(
            (meter.packet_rate, meter.frames_per_second, meter.draw_rate),
            (60, 37, 30)
        );
        meter.record(0, 0, start + Duration::from_secs(4));
        assert_eq!(
            (meter.packet_rate, meter.frames_per_second, meter.draw_rate),
            (0, 0, 0)
        );
    }
    pub fn rates_use_elapsed_time_and_clear_after_an_idle_stream() {
        let mut meter = RateMeter::default();
        let started = meter.started;
        meter.record(60, 1_000_000, started + Duration::from_secs(1));
        assert_eq!(meter.frames_per_second, 60);
        assert_eq!(meter.bits_per_second, 8_000_000);
        meter.record(0, 0, started + Duration::from_secs(3));
        assert_eq!(meter.frames_per_second, 0);
        assert_eq!(meter.bits_per_second, 0);
    }
}
