use campfire_application::media_statistics::SendPressureSample;
use std::{
    sync::{
        Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

/// Network feedback passed to the capture worker for bitrate and keyframe control.
#[derive(Clone, Copy, Default, serde::Serialize, serde::Deserialize)]
pub struct VideoEgressFeedback {
    pub viewers: usize,
    /// A new group can arrive between two polls of the capture process.
    #[serde(default)]
    pub audience_epoch: u64,
    #[serde(default)]
    pub hevc_compatible: bool,
    /// Local decoding consumes video, but is never a network or audio viewer.
    #[serde(default)]
    pub local_preview: bool,
    pub blocked_writes: u64,
    /// Edge signal for withdrawing a recent upward probe. This is separate
    /// from sustained delay, which can reduce an established target.
    #[serde(default)]
    pub queue_rises: u64,
    pub delay_samples: u64,
    pub loss_samples: u64,
    pub high_latency_path_active: bool,
    #[serde(default)]
    pub bandwidth_estimate_bps: Option<u64>,
    #[serde(default)]
    pub keyframe_request: u64,
}

impl VideoEgressFeedback {
    pub fn video_requested(&self) -> bool {
        self.viewers != 0 || self.local_preview
    }
}

#[derive(Default, Clone, Copy)]
struct Audience {
    remote: usize,
    hevc_compatible: bool,
    local_preview: bool,
    remote_epoch: u64,
    keyframe_request: u64,
}

impl Audience {
    fn needs_video(self) -> bool {
        self.remote != 0 || self.local_preview
    }
}

/// Shared counters and recent path estimates for one outgoing screen stream.
#[derive(Default)]
pub struct VideoSendPressure {
    // The encoder must never see a count from a new audience together
    // with an old compatibility flag, even across a worker process.
    audience: Mutex<Audience>,
    demand_changed: tokio::sync::Notify,
    blocked_writes: AtomicU64,
    queue_rises: AtomicU64,
    delay_samples: AtomicU64,
    loss_samples: AtomicU64,
    last_high_latency: Mutex<Option<Instant>>,
    // All viewers receive the same encoded stream. Use the lowest recent QUIC estimate.
    bandwidth_sample: Mutex<Option<(Instant, u64)>>,
    last_keyframe_request: Mutex<Option<Instant>>,
}

impl VideoSendPressure {
    pub fn sample(&self) -> SendPressureSample {
        SendPressureSample {
            blocked_writes: self.blocked_writes.load(Ordering::Relaxed),
            delay_samples: self.delay_samples.load(Ordering::Relaxed),
            loss_samples: self.loss_samples.load(Ordering::Relaxed),
        }
    }

    pub fn update_from_client(&self, feedback: VideoEgressFeedback) {
        self.update_audience(|current| {
            current.remote = feedback.viewers;
            current.remote_epoch = feedback.audience_epoch;
            current.hevc_compatible = feedback.hevc_compatible;
            current.local_preview = feedback.local_preview;
            current.keyframe_request = feedback.keyframe_request;
        });
        *self.bandwidth_sample.lock().unwrap() = feedback
            .bandwidth_estimate_bps
            .map(|bps| (Instant::now(), bps));
        self.blocked_writes
            .store(feedback.blocked_writes, Ordering::Relaxed);
        self.queue_rises
            .store(feedback.queue_rises, Ordering::Relaxed);
        self.delay_samples
            .store(feedback.delay_samples, Ordering::Relaxed);
        self.loss_samples
            .store(feedback.loss_samples, Ordering::Relaxed);
        *self.last_high_latency.lock().unwrap() =
            feedback.high_latency_path_active.then(Instant::now);
    }

    pub fn set_audience(&self, viewers: usize, hevc_compatible: bool) {
        self.update_audience(|current| {
            // A new QUIC stream cannot start with a predicted frame. Each new
            // destination needs its own request even within the decoder cooldown.
            if viewers > current.remote
                || (viewers != 0 && current.hevc_compatible != hevc_compatible)
            {
                current.keyframe_request = current.keyframe_request.wrapping_add(1);
            }
            if current.remote == 0 && viewers != 0 {
                current.remote_epoch = current.remote_epoch.wrapping_add(1);
            }
            current.remote = viewers;
            current.hevc_compatible = hevc_compatible;
        });
    }

    pub fn set_local_preview(&self, enabled: bool) {
        self.update_audience(|current| {
            if enabled && !current.local_preview {
                current.keyframe_request = current.keyframe_request.wrapping_add(1);
            }
            current.local_preview = enabled;
        });
    }

    /// The epoch changes even when everyone leaves and rejoins between audio callbacks.
    pub fn audio_audience(&self) -> Option<u64> {
        let audience = self.audience.lock().unwrap();
        (audience.remote != 0).then_some(audience.remote_epoch)
    }

    fn update_audience(&self, update: impl FnOnce(&mut Audience)) {
        let mut current = self.audience.lock().unwrap();
        let previous = *current;
        update(&mut current);
        current.hevc_compatible &= current.remote != 0;
        if current.needs_video() != previous.needs_video()
            || (current.needs_video() && current.keyframe_request != previous.keyframe_request)
        {
            // One capture loop per worker. Retain the permit across cancelled frame reads.
            self.demand_changed.notify_one();
        }
    }

    /// Returns false when an idle source can release its encoder without
    /// waiting for the capture backend to produce another frame.
    pub async fn wait_for_video_change(&self, handled: u64, encoding: bool) -> bool {
        loop {
            let current = *self.audience.lock().unwrap();
            if current.needs_video() != encoding
                || (encoding && current.keyframe_request != handled)
            {
                return current.needs_video();
            }
            self.demand_changed.notified().await;
        }
    }

    pub fn feedback(&self) -> VideoEgressFeedback {
        let audience = *self.audience.lock().unwrap();
        let pressure = self.sample();
        VideoEgressFeedback {
            viewers: audience.remote,
            audience_epoch: audience.remote_epoch,
            hevc_compatible: audience.hevc_compatible,
            local_preview: audience.local_preview,
            blocked_writes: pressure.blocked_writes,
            queue_rises: self.queue_rises.load(Ordering::Relaxed),
            delay_samples: pressure.delay_samples,
            loss_samples: pressure.loss_samples,
            high_latency_path_active: self.high_latency_path_active(Instant::now()),
            bandwidth_estimate_bps: self.recent_bandwidth(Instant::now()),
            keyframe_request: audience.keyframe_request,
        }
    }

    pub(crate) fn request_keyframe(&self, now: Instant) {
        let mut last = self.last_keyframe_request.lock().unwrap();
        if last.is_none_or(|previous| {
            now.saturating_duration_since(previous) >= super::KEYFRAME_REQUEST_INTERVAL
        }) {
            *last = Some(now);
            self.request_stream_start();
        }
    }

    pub(crate) fn request_stream_start(&self) {
        self.update_audience(|current| {
            current.keyframe_request = current.keyframe_request.wrapping_add(1);
        });
    }

    fn recent_bandwidth(&self, now: Instant) -> Option<u64> {
        self.bandwidth_sample
            .lock()
            .unwrap()
            .filter(|(start, _)| now.saturating_duration_since(*start) < PATH_ACTIVITY_WINDOW)
            .map(|(_, bps)| bps)
    }

    pub(super) fn observe_bandwidth(&self, now: Instant, bps: Option<u64>) {
        if let Some(rate) = bps.filter(|&rate| rate > 0) {
            let mut sample = self.bandwidth_sample.lock().unwrap();
            match sample.as_mut() {
                Some((start, minimum))
                    if now.saturating_duration_since(*start) < PATH_ACTIVITY_WINDOW =>
                {
                    *minimum = rate.min(*minimum)
                }
                _ => *sample = Some((now, rate)),
            }
        }
    }

    pub(super) fn record(&self) {
        self.blocked_writes.fetch_add(1, Ordering::Relaxed);
    }

    pub(super) fn record_queue_rise(&self) {
        self.queue_rises.fetch_add(1, Ordering::Relaxed);
    }

    pub(super) fn record_delay(&self) {
        self.delay_samples.fetch_add(1, Ordering::Relaxed);
    }

    pub(super) fn record_loss(&self) {
        self.loss_samples.fetch_add(1, Ordering::Relaxed);
    }

    pub(super) fn observe_path_rtt(&self, now: Instant, round_trip: Duration) {
        if round_trip >= HIGH_LATENCY_RTT {
            let mut last = self
                .last_high_latency
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            *last = Some(last.map_or(now, |previous| previous.max(now)));
        }
    }

    fn high_latency_path_active(&self, now: Instant) -> bool {
        self.last_high_latency
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .is_some_and(|sampled| now.saturating_duration_since(sampled) < PATH_ACTIVITY_WINDOW)
    }
}

const HIGH_LATENCY_RTT: Duration = Duration::from_millis(400);
const PATH_ACTIVITY_WINDOW: Duration = Duration::from_secs(1);
const RTT_SAMPLE_PERIOD: Duration = Duration::from_millis(125);
const RTT_BASELINE_IDLE: Duration = Duration::from_secs(2);
const QUEUE_DELAY_THRESHOLD: Duration = Duration::from_millis(12);

#[derive(Default)]
pub(super) struct VideoPathDelay {
    previous_sample: Option<(Instant, Duration)>,
    elevated_since: Option<Instant>,
}

impl VideoPathDelay {
    pub(super) fn needs_sample(&self, now: Instant) -> bool {
        self.previous_sample
            .is_none_or(|(sampled, _)| now.saturating_duration_since(sampled) >= RTT_SAMPLE_PERIOD)
    }

    pub(super) fn began_rising(&self, now: Instant) -> bool {
        self.elevated_since == Some(now)
    }

    pub(super) fn observe(&mut self, now: Instant, round_trip: Duration) -> bool {
        let previous = self
            .previous_sample
            .filter(|(sampled, _)| now.saturating_duration_since(*sampled) < RTT_BASELINE_IDLE);
        if previous.is_none() {
            self.elevated_since = None;
        }
        let baseline = previous.map_or(round_trip, |(_, minimum)| minimum.min(round_trip));
        self.previous_sample = Some((now, baseline));
        let threshold = QUEUE_DELAY_THRESHOLD.max(baseline / 5);
        if round_trip.saturating_sub(baseline) < threshold {
            self.elevated_since = None;
            return false;
        }
        // A brief RTT excursion is not evidence of sustained sender queueing.
        let elevated_since = *self.elevated_since.get_or_insert(now);
        now.saturating_duration_since(elevated_since) >= 2 * RTT_SAMPLE_PERIOD
    }
}

const LOSS_SAMPLE_INTERVAL: Duration = Duration::from_secs(1);
const LOSS_BASELINE_IDLE: Duration = Duration::from_secs(2);
const MINIMUM_LOSS_SAMPLE_BYTES: u64 = 24_000;
const CONGESTION_LOSS_PERCENT: u64 = 3;

struct LossWindow {
    sampled_at: Instant,
    sent_bytes: u64,
    lost_bytes: u64,
}

#[derive(Default)]
pub(super) struct VideoPathLoss {
    previous_window: Option<LossWindow>,
}

impl VideoPathLoss {
    pub(super) fn observe(&mut self, now: Instant, sent_bytes: u64, lost_bytes: u64) -> bool {
        let window = LossWindow {
            sampled_at: now,
            sent_bytes,
            lost_bytes,
        };
        let Some(previous) = &self.previous_window else {
            self.previous_window = Some(window);
            return false;
        };
        let elapsed = now.saturating_duration_since(previous.sampled_at);
        if elapsed < LOSS_SAMPLE_INTERVAL {
            return false;
        }
        let sent = sent_bytes.saturating_sub(previous.sent_bytes);
        let lost = lost_bytes.saturating_sub(previous.lost_bytes);
        self.previous_window = Some(window);
        elapsed < LOSS_BASELINE_IDLE
            && sent >= MINIMUM_LOSS_SAMPLE_BYTES
            && lost.saturating_mul(100) >= sent.saturating_mul(CONGESTION_LOSS_PERCENT)
    }
}

#[cfg(feature = "test-support")]
pub(super) mod test_support {
    use super::*;

    pub fn keyframe_requests_are_coalesced_and_reach_the_capture_worker() {
        let room = VideoSendPressure::default();
        let capture = VideoSendPressure::default();
        let now = Instant::now();
        room.request_keyframe(now);
        room.request_keyframe(now + Duration::from_millis(100));
        capture.update_from_client(room.feedback());
        assert_eq!(capture.feedback().keyframe_request, 1);
        room.request_keyframe(now + super::super::KEYFRAME_REQUEST_INTERVAL);
        capture.update_from_client(room.feedback());
        assert_eq!(capture.feedback().keyframe_request, 2);
    }

    pub fn only_recent_path_estimates_limit_the_shared_stream() {
        let pressure = VideoSendPressure::default();
        let now = Instant::now();
        for bps in [Some(100_000_000), Some(30_000_000), None, Some(60_000_000)] {
            pressure.observe_bandwidth(now, bps);
        }
        assert_eq!(pressure.recent_bandwidth(now), Some(30_000_000));
        let capture = VideoSendPressure::default();
        capture.update_from_client(pressure.feedback());
        assert_eq!(capture.feedback().bandwidth_estimate_bps, Some(30_000_000));
        assert_eq!(pressure.recent_bandwidth(now + PATH_ACTIVITY_WINDOW), None);
        pressure.observe_bandwidth(now + PATH_ACTIVITY_WINDOW, Some(90_000_000));
        assert_eq!(
            pressure.recent_bandwidth(now + PATH_ACTIVITY_WINDOW),
            Some(90_000_000)
        );
    }

    pub fn sustained_rtt_growth_reports_pressure_but_isolated_spikes_do_not() {
        let now = Instant::now();
        let ms = Duration::from_millis;
        let mut delay = VideoPathDelay::default();
        assert!(delay.needs_sample(now));
        assert!(!delay.observe(now, ms(35)));
        assert!(!delay.needs_sample(now + ms(124)));
        assert!(delay.needs_sample(now + ms(125)));
        assert!(!delay.observe(now + ms(125), ms(46)));
        assert!(!delay.observe(now + ms(250), ms(47)));
        assert!(delay.began_rising(now + ms(250)));
        let sender = VideoSendPressure::default();
        let capture = VideoSendPressure::default();
        sender.record_queue_rise();
        capture.update_from_client(sender.feedback());
        assert_eq!(capture.feedback().queue_rises, 1);
        assert_eq!(capture.feedback().delay_samples, 0);
        assert!(!delay.observe(now + ms(375), ms(40)));
        assert!(!delay.observe(now + ms(500), ms(53)));
        assert!(!delay.observe(now + ms(625), ms(51)));
        assert!(!delay.began_rising(now + ms(625)));
        assert!(delay.observe(now + ms(750), ms(49)));
        assert!(!delay.observe(now + ms(2800), ms(125)));
        assert!(!delay.observe(now + ms(3100), ms(149)));
        assert!(!delay.observe(now + ms(3350), ms(150)));
        assert!(!delay.observe(now + ms(3475), ms(151)));
        assert!(delay.observe(now + ms(3600), ms(151)));
    }

    pub fn loss_pressure_uses_recent_bytes_and_ignores_sparse_traffic() {
        let start = Instant::now();
        let mut loss = VideoPathLoss::default();
        assert!(!loss.observe(start, 100_000, 60_000));
        assert!(!loss.observe(start + Duration::from_millis(500), 150_000, 63_000));
        assert!(loss.observe(start + Duration::from_secs(1), 200_000, 63_000));
        assert!(!loss.observe(start + Duration::from_secs(2), 300_000, 65_999));
        assert!(!loss.observe(start + Duration::from_secs(3), 301_000, 66_900));
        assert!(!loss.observe(start + Duration::from_secs(6), 401_000, 120_000));
        assert!(!loss.observe(start + Duration::from_secs(7), 501_000, 120_000));
    }

    pub fn an_inactive_high_latency_viewer_clears_after_the_observation_window() {
        let now = Instant::now();
        let pressure = VideoSendPressure::default();
        pressure.observe_path_rtt(now, Duration::from_millis(900));
        assert!(pressure.high_latency_path_active(now));
        pressure.observe_path_rtt(now + Duration::from_millis(999), Duration::from_millis(20));
        assert!(!pressure.high_latency_path_active(now + PATH_ACTIVITY_WINDOW));
    }
}

#[cfg(test)]
#[tokio::test]
async fn local_preview_only_wakes_video_and_stays_out_of_the_remote_audience() {
    let source = VideoSendPressure::default();
    let worker = VideoSendPressure::default();
    source.set_local_preview(true);
    worker.update_from_client(source.feedback());
    assert!(worker.feedback().video_requested());
    assert!(source.audio_audience().is_none() && worker.audio_audience().is_none());
    assert!(!worker.feedback().hevc_compatible);
    source.set_audience(2, true);
    assert!(source.feedback().local_preview);
    let first_audio = source.audio_audience().unwrap();
    source.set_local_preview(false);
    assert_eq!(source.audio_audience(), Some(first_audio));
    assert!(source.feedback().hevc_compatible);
    source.set_audience(0, false);
    worker.update_from_client(source.feedback());
    assert!(!worker.feedback().video_requested());
    let mut pending =
        std::pin::pin!(worker.wait_for_video_change(worker.feedback().keyframe_request, false));
    tokio::select! {
        biased;
        _ = &mut pending => panic!("a stale wake must not resume an idle encoder"),
        _ = std::future::ready(()) => {}
    }
    source.set_audience(1, false);
    worker.update_from_client(source.feedback());
    tokio::time::timeout(Duration::from_secs(1), pending)
        .await
        .unwrap();
    assert!(worker.audio_audience().is_some() && worker.feedback().video_requested());
    assert_ne!(source.audio_audience(), Some(first_audio));
    let handled = worker.feedback().keyframe_request;
    let previous = worker.feedback().audience_epoch;
    source.set_audience(0, false);
    source.set_audience(1, false);
    worker.update_from_client(source.feedback());
    assert_ne!(worker.feedback().audience_epoch, previous);
    assert_eq!(worker.audio_audience(), source.audio_audience());
    tokio::time::timeout(
        Duration::from_secs(1),
        worker.wait_for_video_change(handled, true),
    )
    .await
    .unwrap();
    let handled = worker.feedback().keyframe_request;
    worker.update_from_client(source.feedback());
    assert_eq!(handled, worker.feedback().keyframe_request);
}

#[cfg(test)]
#[tokio::test]
async fn each_new_video_stream_gets_a_frame_and_the_last_departure_releases_a_stalled_encoder() {
    let source = VideoSendPressure::default();
    let worker = VideoSendPressure::default();
    source.set_audience(1, false);
    source.request_keyframe(Instant::now());
    worker.update_from_client(source.feedback());
    let mut revision = worker.feedback().keyframe_request;
    for viewers in [2, 3] {
        source.set_audience(viewers, false);
        worker.update_from_client(source.feedback());
        assert_ne!(worker.feedback().keyframe_request, revision);
        revision = worker.feedback().keyframe_request;
        source.set_audience(viewers, false);
        assert_eq!(source.feedback().keyframe_request, revision);
    }
    source.request_stream_start();
    assert_ne!(source.feedback().keyframe_request, revision);
    worker.update_from_client(source.feedback());
    let handled = worker.feedback().keyframe_request;
    let wait = worker.wait_for_video_change(handled, true);
    let leave = async {
        tokio::task::yield_now().await;
        source.set_audience(0, false);
        worker.update_from_client(source.feedback());
    };
    let (active, ()) =
        tokio::time::timeout(Duration::from_secs(1), async { tokio::join!(wait, leave) })
            .await
            .unwrap();
    assert!(!active);
}

#[cfg(test)]
#[test]
fn first_hevc_viewer_and_worker_feedback_are_published_as_one_snapshot() {
    let source = VideoSendPressure::default();
    let worker = VideoSendPressure::default();
    let barrier = std::sync::Barrier::new(2);
    std::thread::scope(|scope| {
        scope.spawn(|| {
            barrier.wait();
            for index in 0..5_000 {
                source.set_audience(index % 2, true);
                worker.update_from_client(source.feedback());
            }
        });
        barrier.wait();
        for _ in 0..5_000 {
            for pressure in [&source, &worker] {
                let snapshot = pressure.feedback();
                assert_eq!(snapshot.hevc_compatible, snapshot.viewers == 1);
            }
        }
    });
    assert!(worker.feedback().hevc_compatible);
    source.set_audience(2, false);
    worker.update_from_client(source.feedback());
    assert_eq!(worker.feedback().viewers, 2);
    assert!(!worker.feedback().hevc_compatible);
}
