use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct SourceStages {
    pub capture_wait_us: Option<u32>,
    pub encode_us: Option<u32>,
    pub enqueue_wait_us: Option<u32>,
}

impl SourceStages {
    pub(crate) fn label(self) -> String {
        let duration = |micros: Option<u32>| {
            micros.map_or_else(
                || "—".into(),
                |value| format!("{:.1} мс", f64::from(value) / 1_000.0),
            )
        };
        format!(
            "Среднее у источника · Ожидание захвата: {} · Подготовка и кодирование: {} · Очередь отправки: {}",
            duration(self.capture_wait_us),
            duration(self.encode_us),
            duration(self.enqueue_wait_us)
        )
    }
}

#[derive(Default)]
pub(super) struct DurationAverage {
    sample: Option<(Instant, u64)>,
}

impl DurationAverage {
    pub(super) fn record(&mut self, elapsed: Duration, now: Instant) {
        let sample = elapsed.as_micros().min(u128::from(u32::MAX)) as u64;
        let average = self
            .sample
            .filter(|(last, _)| now.saturating_duration_since(*last) <= Duration::from_secs(2))
            .map_or(sample, |(_, average)| (average * 15 + sample).div_ceil(16));
        self.sample = Some((now, average));
    }

    pub(super) fn read(&self, now: Instant) -> Option<u32> {
        let (last, average) = self.sample?;
        (now.saturating_duration_since(last) <= Duration::from_secs(2))
            .then(|| (average / 100 * 100) as u32)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct RecentPresentation {
    pub replaced: u64,
    pub longest_gap_ms: u64,
}

impl RecentPresentation {
    pub(crate) fn label(self) -> String {
        let gap = if self.longest_gap_ms == 0 {
            "—".into()
        } else {
            format!("{} мс", self.longest_gap_ms)
        };
        format!(
            "За 5 с · Заменено до показа: {}\nМакс. интервал между кадрами: {gap}",
            self.replaced
        )
    }
}

// Aggregate in 100 ms bins, so storage is constant regardless of stream FPS.
const WINDOW_BUCKETS: u64 = 50;
const BUCKETS: usize = WINDOW_BUCKETS as usize + 1;

#[derive(Clone, Copy, Default)]
struct Bucket {
    tick: u64,
    summary: RecentPresentation,
}

pub(super) struct PresentationHistory {
    origin: Instant,
    buckets: [Bucket; BUCKETS],
}

impl Default for PresentationHistory {
    fn default() -> Self {
        Self {
            origin: Instant::now(),
            buckets: [Bucket::default(); BUCKETS],
        }
    }
}

impl PresentationHistory {
    fn tick(&self, now: Instant) -> u64 {
        (now.saturating_duration_since(self.origin).as_millis() / 100) as u64
    }

    pub(super) fn record(&mut self, now: Instant, replaced: u64, gap_ms: u64) {
        let tick = self.tick(now);
        let bucket = &mut self.buckets[(tick % BUCKETS as u64) as usize];
        if bucket.tick != tick {
            *bucket = Bucket {
                tick,
                summary: RecentPresentation::default(),
            };
        }
        bucket.summary.replaced = bucket.summary.replaced.saturating_add(replaced);
        bucket.summary.longest_gap_ms = bucket.summary.longest_gap_ms.max(gap_ms);
    }

    pub(super) fn read(&self, now: Instant) -> RecentPresentation {
        let tick = self.tick(now);
        let mut result = RecentPresentation::default();
        for bucket in &self.buckets {
            if (tick.saturating_sub(WINDOW_BUCKETS)..=tick).contains(&bucket.tick) {
                result.replaced = result.replaced.saturating_add(bucket.summary.replaced);
                result.longest_gap_ms = result.longest_gap_ms.max(bucket.summary.longest_gap_ms);
            }
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stage_average_expires_and_restarts_at_the_next_sample() {
        let mut average = DurationAverage::default();
        let now = Instant::now();
        assert_eq!(average.read(now), None);
        average.record(Duration::from_millis(10), now);
        average.record(Duration::from_millis(18), now + Duration::from_millis(10));
        assert_eq!(average.read(now + Duration::from_secs(1)), Some(10_500));
        assert_eq!(average.read(now + Duration::from_secs(3)), None);
        average.record(Duration::from_millis(6), now + Duration::from_secs(3));
        assert_eq!(average.read(now + Duration::from_secs(3)), Some(6_000));
    }

    #[test]
    fn summaries_keep_only_recent_bins_and_expire_after_idle() {
        let mut history = PresentationHistory::default();
        let first = history.origin;
        history.record(first, 12, 300);
        history.record(first + Duration::from_secs(3), 2, 55);
        assert_eq!(
            history.read(first + Duration::from_secs(4)),
            RecentPresentation {
                replaced: 14,
                longest_gap_ms: 300
            }
        );
        assert_eq!(
            history.read(first + Duration::from_millis(5_100)),
            RecentPresentation {
                replaced: 2,
                longest_gap_ms: 55
            }
        );
        assert_eq!(
            history.read(first + Duration::from_secs(9)),
            RecentPresentation::default()
        );
    }
}
