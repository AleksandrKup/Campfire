use crate::media::codec_workers::{CodecTask, CodecWorkers};
pub use crate::media::stream_statistics::StreamStatistics;
use bytes::Bytes;
use campfire_application::playback::{DecoderFactory, FrameSource};
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

use super::{DecodedVideoFrame, EncodedVideoPacket};
#[cfg(windows)]
use crate::media::codec_process::PresentationDevices;
use crate::media::codec_process::{Control, RemoteDecoder};
mod input_queue;
mod playout;
use input_queue::{InputQueue, QueuedFrame};
use playout::Playout;

#[derive(Default)]
pub(crate) struct PlayerWorkers {
    threads: Arc<CodecWorkers<()>>,
    #[cfg(windows)]
    presentation_devices: Arc<PresentationDevices>,
}

impl DecoderFactory for PlayerWorkers {
    type Decoder = Player;

    fn start_decoder(&self, wake: impl Fn(Duration) + Send + 'static) -> Player {
        Player::with_frame_notification(self, wake)
    }

    fn release_idle(&self) {
        self.threads.release_idle();
    }
}

pub struct Player {
    input: Option<Arc<PlayerInput>>,
    playout: Arc<Mutex<Playout<Arc<DecodedVideoFrame>>>>,
    pub(in crate::media) stats: Arc<StreamStatistics>,
    pub errors: mpsc::Receiver<String>,
    stopped: Arc<AtomicBool>,
    process: Control,
    task: Option<CodecTask<()>>,
}

pub(crate) struct PlayerInput {
    queue: Arc<InputQueue>,
    stats: Arc<StreamStatistics>,
}

impl PlayerInput {
    #[cfg(all(test, windows))]
    pub(crate) fn without_decoder_for_fixture() -> Arc<Self> {
        Arc::new(Self {
            queue: Arc::default(),
            stats: Arc::default(),
        })
    }

    #[cfg(all(test, windows))]
    pub(crate) fn receive_for_fixture(&self, timeout: Duration) -> Option<Bytes> {
        self.queue.recv(Some(timeout)).ok().map(|frame| frame.bytes)
    }

    pub(crate) fn submit(&self, bytes: Bytes) -> bool {
        self.stats.record_packet(bytes.len());
        let arrival = Instant::now();
        let keyframe = EncodedVideoPacket::is_queue_keyframe(&bytes);
        let (skipped, needs_keyframe) = self.queue.submit(QueuedFrame {
            bytes,
            arrival,
            keyframe,
        });
        if skipped != 0 {
            self.stats
                .queue_skipped
                .fetch_add(skipped as u64, Ordering::Relaxed);
        }
        needs_keyframe
    }
}
impl Player {
    pub(crate) fn statistics(
        &self,
    ) -> &dyn campfire_application::media_statistics::VideoStatistics {
        self.stats.as_ref()
    }

    #[cfg(test)]
    pub fn new() -> Self {
        Self::with_workers(&PlayerWorkers::default())
    }

    #[cfg(test)]
    pub(crate) fn with_workers(workers: &PlayerWorkers) -> Self {
        Self::with_frame_notification(workers, |_| {})
    }

    pub(crate) fn with_frame_notification(
        workers: &PlayerWorkers,
        notify_frame_ready: impl Fn(Duration) + Send + 'static,
    ) -> Self {
        let queue = Arc::new(InputQueue::default());
        let receiver = queue.clone();
        let playout = Arc::new(Mutex::new(Playout::new()));
        let output = playout.clone();
        let stats = Arc::new(StreamStatistics::default());
        let counters = stats.clone();
        let (error_sender, errors) = mpsc::channel();
        let stopped = Arc::new(AtomicBool::new(false));
        let stop_requested = stopped.clone();
        let process = Control::default();
        let control = process.clone();
        #[cfg(windows)]
        let presentation_devices = workers.presentation_devices.clone();
        let task = workers.threads.start(move |_| {
            let mut decoder = None;
            let mut decoder_ready_at = None;
            let mut wait_for_keyframe = false;
            loop {
                let timeout = decoder
                    .is_some()
                    .then_some(crate::media::codec_workers::CODEC_IDLE_TIMEOUT);
                let QueuedFrame {
                    bytes,
                    arrival,
                    keyframe,
                } = match receiver.recv(timeout) {
                    Ok(frame) => frame,
                    Err(mpsc::RecvTimeoutError::Timeout) => {
                        decoder.take();
                        continue;
                    }
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                };
                if stop_requested.load(Ordering::Acquire) {
                    break;
                }
                let queued_since =
                    decoder_ready_at.map_or(arrival, |ready: Instant| ready.max(arrival));
                if queued_since.elapsed() > Duration::from_millis(150) {
                    counters.late_skipped.fetch_add(1, Ordering::Relaxed);
                    wait_for_keyframe = true;
                    continue;
                }
                let starting = decoder.is_none();
                let decoded = (|| -> anyhow::Result<_> {
                    if decoder.is_none() {
                        if !keyframe {
                            counters.keyframe_skipped.fetch_add(1, Ordering::Relaxed);
                            return Ok(None);
                        }
                        decoder = Some(RemoteDecoder::start(
                            &control,
                            #[cfg(windows)]
                            presentation_devices.clone(),
                        )?);
                    }
                    Ok(Some(
                        decoder
                            .as_mut()
                            .unwrap()
                            .decode(&bytes, std::mem::take(&mut wait_for_keyframe))?,
                    ))
                })();
                match decoded {
                    Ok(None) => {}
                    Ok(Some(decoded)) => {
                        if starting {
                            // The first decode starts the codec process and hardware session.
                            // Give the bounded queue its normal window after that startup.
                            decoder_ready_at = Some(Instant::now());
                        }
                        counters
                            .keyframe_skipped
                            .fetch_add(decoded.skipped, Ordering::Relaxed);
                        if let Some(frame) = decoded.frame {
                            for _ in 0..decoded.frames {
                                counters
                                    .record_frame(frame.surface.width(), frame.surface.height());
                            }
                            let (skipped, wake) = output.lock().unwrap().push(
                                frame.session,
                                frame.timestamp_us,
                                Instant::now(),
                                frame,
                            );
                            counters.presentation_skipped.fetch_add(
                                (decoded.frames.saturating_sub(1) + skipped) as u64,
                                Ordering::Relaxed,
                            );
                            if let Some(delay) = wake {
                                notify_frame_ready(delay);
                            }
                        }
                    }
                    Err(_) if stop_requested.load(Ordering::Acquire) => break,
                    Err(error) => {
                        counters.decode_errors.fetch_add(1, Ordering::Relaxed);
                        decoder.take();
                        eprintln!("video decode: {error:#}");
                        let _ = error_sender.send(
                            "Не удалось прочитать видеопоток. Ожидаем следующий ключевой кадр"
                                .into(),
                        );
                    }
                }
            }
        });
        Self {
            input: Some(Arc::new(PlayerInput {
                queue,
                stats: stats.clone(),
            })),
            playout,
            stats,
            errors,
            stopped,
            process,
            task: Some(task),
        }
    }
    #[cfg(all(test, windows))]
    pub(crate) fn interrupt_decoder_fixture(&self) {
        self.process.interrupt_fixture();
    }
    pub(crate) fn input(&self) -> std::sync::Weak<PlayerInput> {
        Arc::downgrade(self.input.as_ref().unwrap())
    }
    #[cfg(test)]
    pub fn submit(&self, bytes: Bytes) {
        self.input.as_ref().unwrap().submit(bytes);
    }
    #[cfg(all(test, windows))]
    pub(crate) fn queue_fixture_frame(&self, frame: Arc<DecodedVideoFrame>) {
        self.playout
            .lock()
            .unwrap()
            .push(frame.session, frame.timestamp_us, Instant::now(), frame);
    }

    #[cfg(test)]
    pub(crate) fn seed_grid_fixture_statistics(&self) {
        self.stats.record_frame(3840, 2160);
        self.stats.frames.store(120, Ordering::Relaxed);
        self.stats.presentation_skipped.store(8, Ordering::Relaxed);
        self.stats.decode_errors.store(2, Ordering::Relaxed);
    }

    #[cfg(test)]
    pub fn take_latest(&self) -> Option<Arc<DecodedVideoFrame>> {
        self.take_due(Instant::now()).0
    }
}

impl FrameSource for Player {
    type Frame = Arc<DecodedVideoFrame>;
    type Error = String;

    fn take_due(&self, now: Instant) -> (Option<Self::Frame>, Option<Duration>) {
        let (frame, skipped, next) = self.playout.lock().unwrap().take_due(now);
        self.stats
            .presentation_skipped
            .fetch_add(skipped as u64, Ordering::Relaxed);
        (frame, next)
    }

    fn take_error(&self) -> Option<Self::Error> {
        self.errors.try_recv().ok()
    }
}
impl Drop for Player {
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::Release);
        if let Some(input) = self.input.take() {
            input.queue.close();
        }
        self.process.stop();
        self.task.take();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use input_queue::CAPACITY;

    fn packet(sequence: u64, keyframe: bool, payload_is_idr: bool) -> Bytes {
        EncodedVideoPacket {
            session: 1,
            sequence,
            timestamp: sequence * 16_667,
            width: 1920,
            height: 1080,
            keyframe,
            payload: Bytes::from_static(if payload_is_idr {
                &[0, 0, 1, 0x65]
            } else {
                &[0, 0, 1, 0x41]
            }),
        }
        .pack()
        .unwrap()
    }

    fn test_input() -> PlayerInput {
        PlayerInput {
            queue: Arc::default(),
            stats: Arc::default(),
        }
    }

    fn queued_sequences(input: &PlayerInput) -> Vec<u64> {
        std::iter::from_fn(|| input.queue.recv(Some(Duration::ZERO)).ok())
            .map(|frame| EncodedVideoPacket::parse(frame.bytes).unwrap().sequence)
            .collect()
    }

    #[test]
    fn overflow_keeps_the_newest_queued_keyframe_and_its_following_frames() {
        let input = test_input();
        let capacity = CAPACITY as u64;
        for sequence in 0..=capacity {
            let keyframe = matches!(sequence, 0 | 5 | 12);
            input.submit(packet(sequence, keyframe, keyframe));
        }
        assert_eq!(input.stats.queue_skipped.load(Ordering::Relaxed), 12);
        assert_eq!(
            queued_sequences(&input),
            (12..=capacity).collect::<Vec<_>>()
        );
    }

    #[test]
    fn full_queue_accepts_an_incoming_valid_keyframe() {
        let input = test_input();
        let capacity = CAPACITY as u64;
        for sequence in 0..capacity {
            input.submit(packet(sequence, false, false));
        }
        input.submit(packet(capacity, true, true));
        input.submit(packet(capacity + 1, false, false));
        assert_eq!(input.stats.queue_skipped.load(Ordering::Relaxed), capacity);
        assert_eq!(queued_sequences(&input), [capacity, capacity + 1]);
    }

    #[test]
    fn lost_dependencies_require_a_valid_keyframe_even_if_queue_has_space_again() {
        let input = test_input();
        let capacity = CAPACITY as u64;
        for sequence in 0..capacity {
            input.submit(packet(sequence, sequence == 0, sequence == 0));
        }
        assert!(input.submit(packet(capacity, true, false)));
        assert_eq!(queued_sequences(&input), (0..capacity).collect::<Vec<_>>());
        assert!(input.submit(packet(capacity + 1, false, false)));
        assert!(input.submit(packet(capacity + 2, true, false)));
        assert!(!input.submit(packet(capacity + 3, true, true)));
        assert!(!input.submit(packet(capacity + 4, false, false)));
        assert_eq!(input.stats.queue_skipped.load(Ordering::Relaxed), 3);
        assert_eq!(queued_sequences(&input), [capacity + 3, capacity + 4]);
    }
}
