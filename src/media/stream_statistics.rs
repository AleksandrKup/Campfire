use std::{
    sync::{
        Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};
mod live;
use live::{DurationAverage, PresentationHistory};
pub(crate) use live::{RecentPresentation, SourceStages};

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
    sent_bytes: AtomicU64,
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

    pub(crate) fn viewer_rates(&self) -> (u16, u16, u16, u32) {
        let mut meter = self.meter.lock().unwrap();
        meter.record(0, 0, Instant::now());
        (
            meter.packet_rate.min(u16::MAX.into()) as u16,
            meter.frames_per_second.min(u16::MAX.into()) as u16,
            meter.draw_rate.min(u16::MAX.into()) as u16,
            (meter.bits_per_second / 1_000).min(u32::MAX.into()) as u32,
        )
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
        self.record(0, length as u64);
    }
    pub fn record_sent_packet(&self, length: usize) {
        self.sent_bytes.fetch_add(length as u64, Ordering::Relaxed);
        self.record_packet(length);
    }
    pub fn record_frame(&self, width: u32, height: u32) {
        self.width.store(width.into(), Ordering::Relaxed);
        self.height.store(height.into(), Ordering::Relaxed);
        self.frames.fetch_add(1, Ordering::Relaxed);
        self.record(1, 0);
    }
    pub fn label(&self) -> String {
        self.record(0, 0);
        format!(
            "{}×{} · {} кадров/с · {:.1} Мбит/с",
            self.width.load(Ordering::Relaxed),
            self.height.load(Ordering::Relaxed),
            self.frames_per_second.load(Ordering::Relaxed),
            self.bits_per_second.load(Ordering::Relaxed) as f64 / 1_000_000.0
        )
    }
    pub(crate) fn source_rates_label(
        target: Option<u64>,
        encoded: Option<u64>,
        frames: Option<u64>,
        captured: Option<u64>,
    ) -> String {
        let rate = |value: Option<u64>| {
            value.map_or_else(
                || "—".into(),
                |bps| format!("{:.2} Мбит/с", bps as f64 / 1_000_000.0),
            )
        };
        let mut label = format!(
            "У источника · Цель {} · Кодирует {} · {} кадров/с",
            rate(target),
            rate(encoded),
            frames.map_or_else(|| "—".into(), |value| value.to_string())
        );
        if let Some(captured) = captured {
            label.push_str(&format!(" · Захват {captured} кадров/с"));
        }
        label
    }

    pub fn viewer_label(&self, source_target_bps: Option<u64>) -> String {
        let skipped = self
            .queue_skipped
            .load(Ordering::Relaxed)
            .saturating_add(self.late_skipped.load(Ordering::Relaxed))
            .saturating_add(self.keyframe_skipped.load(Ordering::Relaxed));
        let target = source_target_bps.map_or_else(
            || "—".into(),
            |bps| format!("{:.2} Мбит/с", bps as f64 / 1_000_000.0),
        );
        format!(
            "{} · Цель источника {target}\nПропущено до декодирования: {skipped} · заменено до показа: {}",
            self.label(),
            self.presentation_skipped.load(Ordering::Relaxed)
        )
    }
    pub fn details(&self, sending: bool) -> String {
        if sending {
            let target = self.target_bits_per_second.load(Ordering::Relaxed) as f64 / 1_000_000.0;
            let adaptation = if self.bitrate_adjustment_unavailable.load(Ordering::Relaxed) {
                "\nАвтоподстройка битрейта недоступна."
            } else {
                ""
            };
            let encoder = self
                .encoder_name()
                .unwrap_or_else(|| "ещё не запущен".into());
            format!(
                "{}\nЗахват: {} кадров/с\n{}\nКодировщик: {encoder}\nЦель кодера на зрителя: {target:.2} Мбит/с{adaptation}\nКадров подготовлено: {}\nВ очередь передано: {} байт\nБитрейт одного видеопотока с заголовками Campfire; не суммарный uplink.",
                self.label(),
                self.captured_frames_per_second.load(Ordering::Relaxed),
                self.source_stages().label(),
                self.frames.load(Ordering::Relaxed),
                self.sent_bytes.load(Ordering::Relaxed)
            )
        } else {
            let summary = self.label();
            let meter = self.meter.lock().unwrap();
            format!(
                "{summary}\nКадров/с · Получено {} · Декодировано {} · Отрисовано {}\nДекодировано кадров: {}\nПропущено из-за заполненной очереди: {}\nУстарело в очереди: {}\nПропущено в ожидании ключевого кадра: {}\nОшибок декодирования: {}\nЗаменено до показа: {}\n{}",
                meter.packet_rate,
                meter.frames_per_second,
                meter.draw_rate,
                self.frames.load(Ordering::Relaxed),
                self.queue_skipped.load(Ordering::Relaxed),
                self.late_skipped.load(Ordering::Relaxed),
                self.keyframe_skipped.load(Ordering::Relaxed),
                self.decode_errors.load(Ordering::Relaxed),
                self.presentation_skipped.load(Ordering::Relaxed),
                meter.presentation.read(Instant::now()).label()
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stage_rates_separate_packet_arrival_decoding_and_distinct_draws() {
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
    #[test]
    fn rates_use_elapsed_time_and_clear_after_an_idle_stream() {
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
