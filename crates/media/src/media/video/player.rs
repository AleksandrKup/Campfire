use crate::media::codec_workers::{CodecTask, CodecWorkers};
use crate::media::stream_statistics::StreamStatistics;
use bytes::Bytes;
use campfire_application::playback::{DecoderError, DecoderFactory, FrameSource, StreamCodec};
use campfire_application::screen_share::VideoPacketSink;
use std::{
    sync::{
        Arc, Mutex, Weak,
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
pub(crate) mod playout;
use input_queue::{InputQueue, QueuedFrame};
use playout::Playout;

#[derive(Default)]
pub struct PlayerWorkers {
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
    pub(in crate::media) errors: mpsc::Receiver<DecoderError>,
    stopped: Arc<AtomicBool>,
    process: Control,
    task: Option<CodecTask<()>>,
}

struct PlayerInput {
    queue: Arc<InputQueue>,
    stats: Arc<StreamStatistics>,
}

impl VideoPacketSink for PlayerInput {
    fn submit(&self, bytes: Bytes) -> bool {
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
        needs_keyframe || (!keyframe && self.queue.decoder_needs_keyframe())
    }
}
impl Player {
    pub fn frames(&self) -> FramePlayout {
        FramePlayout {
            queue: self.playout.clone(),
            stats: self.stats.clone(),
        }
    }

    pub fn statistics(&self) -> &dyn campfire_application::media_statistics::VideoStatistics {
        self.stats.as_ref()
    }

    #[cfg(feature = "test-support")]
    pub(crate) fn new() -> Self {
        Self::with_workers(&PlayerWorkers::default())
    }

    #[cfg(feature = "test-support")]
    pub(crate) fn with_workers(workers: &PlayerWorkers) -> Self {
        Self::with_frame_notification(workers, |_| {})
    }

    fn with_frame_notification(
        workers: &PlayerWorkers,
        notify_frame_ready: impl Fn(Duration) + Send + 'static,
    ) -> Self {
        let queue = Arc::new(InputQueue::default());
        let receiver = queue.clone();
        let playout = Arc::new(Mutex::new(Playout::new()));
        let output = playout.clone();
        let stats = Arc::new(StreamStatistics::default());
        let counters = stats.clone();
        let (error_sender, errors) = mpsc::sync_channel(8);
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
            let mut software_h264 = false;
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
                    receiver.set_decoder_needs_keyframe(true);
                    wait_for_keyframe = true;
                    continue;
                }
                let starting = decoder.is_none();
                let decoded = (|| -> anyhow::Result<_> {
                    if decoder.is_none() {
                        if !keyframe {
                            counters.keyframe_skipped.fetch_add(1, Ordering::Relaxed);
                            receiver.set_decoder_needs_keyframe(true);
                            return Ok(None);
                        }
                        receiver.starting_decoder(arrival);
                        decoder = Some(RemoteDecoder::start(
                            &control,
                            #[cfg(windows)]
                            presentation_devices.clone(),
                        )?);
                    }
                    decoder
                        .as_mut()
                        .unwrap()
                        .prefer_software_h264(software_h264);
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
                            receiver.set_decoder_needs_keyframe(false);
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
                            counters.record_presentation_skip(
                                decoded.frames.saturating_sub(1) + skipped,
                            );
                            if let Some(delay) = wake {
                                notify_frame_ready(delay);
                            }
                        } else if decoded.skipped != 0 {
                            receiver.set_decoder_needs_keyframe(true);
                        }
                    }
                    Err(_) if stop_requested.load(Ordering::Acquire) => break,
                    Err(error) => {
                        counters.decode_errors.fetch_add(1, Ordering::Relaxed);
                        decoder.take();
                        receiver.set_decoder_needs_keyframe(true);
                        eprintln!("video decode: {error:#}");
                        let report = decoder_error(&bytes, &error);
                        software_h264 |= needs_software_fallback(report.codec, &error);
                        let _ = error_sender.try_send(report);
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
    pub fn input(&self) -> Weak<dyn VideoPacketSink> {
        Arc::<PlayerInput>::downgrade(self.input.as_ref().unwrap())
    }
    #[cfg(feature = "test-support")]
    pub fn submit(&self, bytes: Bytes) {
        self.input.as_ref().unwrap().submit(bytes);
    }
    #[cfg(feature = "test-support")]
    pub fn take_latest(&self) -> Option<Arc<DecodedVideoFrame>> {
        self.take_due(Instant::now()).0
    }
}

pub(in crate::media) fn needs_software_fallback(
    codec: Option<StreamCodec>,
    error: &anyhow::Error,
) -> bool {
    codec == Some(StreamCodec::H264)
        && (error.is::<super::codec::DecoderBackendFailure>()
            // A worker killed by the driver/watchdog closes its private pipe.
            || error.chain().any(|cause| cause.downcast_ref::<std::io::Error>().is_some()))
}

fn decoder_error(packet: &Bytes, error: &anyhow::Error) -> DecoderError {
    let packet = EncodedVideoPacket::parse(packet.clone()).ok();
    DecoderError {
        codec: packet.as_ref().map(|packet| match packet.codec {
            campfire_networking::video_wire::VideoCodec::H264 => StreamCodec::H264,
            campfire_networking::video_wire::VideoCodec::H265 => StreamCodec::H265,
        }),
        session: packet.map(|packet| packet.session),
        detail: format!("Не удалось прочитать видеопоток: {error:#}"),
    }
}

/// Shares only the bounded presentation queue and counters with the paint thread.
/// The session retains ownership of the codec process and its input.
#[derive(Clone)]
pub struct FramePlayout {
    queue: Arc<Mutex<Playout<Arc<DecodedVideoFrame>>>>,
    stats: Arc<StreamStatistics>,
}

impl FramePlayout {
    pub fn take_due(&self, now: Instant) -> (Option<Arc<DecodedVideoFrame>>, Option<Duration>) {
        let (frame, skipped, next) = self.queue.lock().unwrap().take_due(now);
        self.stats.record_presentation_skip(skipped);
        (frame, next)
    }

    pub fn record_draw(&self, id: u64) {
        self.stats.record_draw(id);
    }
}

impl FrameSource for Player {
    type Frame = Arc<DecodedVideoFrame>;
    type Error = DecoderError;

    fn take_due(&self, now: Instant) -> (Option<Self::Frame>, Option<Duration>) {
        self.frames().take_due(now)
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

#[cfg(feature = "test-support")]
pub(crate) mod tests {
    use super::*;
    use input_queue::CAPACITY;

    fn packet(sequence: u64, keyframe: bool, payload_is_idr: bool) -> Bytes {
        EncodedVideoPacket {
            codec: Default::default(),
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

    pub fn decoder_errors_keep_packet_identity_across_both_codec_switches() -> anyhow::Result<()> {
        use campfire_networking::video_wire::VideoCodec;
        for (old, next) in [
            (VideoCodec::H264, VideoCodec::H265),
            (VideoCodec::H265, VideoCodec::H264),
        ] {
            let player = Player::new();
            let packet = |codec, session| {
                EncodedVideoPacket {
                    codec,
                    session,
                    sequence: 0,
                    timestamp: 0,
                    width: 640,
                    height: 360,
                    keyframe: true,
                    // Valid framing but deliberately no SPS/PPS: rejects before native decode.
                    payload: if codec == VideoCodec::H264 {
                        Bytes::from_static(&[0, 0, 1, 0x65, 0x80])
                    } else {
                        Bytes::from_static(&[0, 0, 1, 0x26, 0x01, 0x80])
                    },
                }
                .pack()
                .unwrap()
            };
            player.submit(packet(old, 10));
            let deadline = Instant::now() + Duration::from_secs(8);
            while player.stats.decode_errors.load(Ordering::Relaxed) == 0 {
                anyhow::ensure!(
                    Instant::now() < deadline,
                    "Decoder did not reject malformed keyframe"
                );
                std::thread::sleep(Duration::from_millis(5));
            }
            // Arrival may race with delivery of the old error; it cannot change its identity.
            player.submit(packet(next, 20));
            let error = player.errors.recv_timeout(Duration::from_secs(5))?;
            assert_eq!(error.session, Some(10));
            assert_eq!(
                error.codec,
                Some(match old {
                    VideoCodec::H264 => StreamCodec::H264,
                    VideoCodec::H265 => StreamCodec::H265,
                })
            );
        }
        Ok(())
    }

    pub fn decoder_recovery_requests_a_keyframe_before_the_queue_overflows() {
        let input = test_input();
        assert!(!input.submit(packet(1, false, false)));
        input.queue.set_decoder_needs_keyframe(true);
        assert!(input.submit(packet(2, false, false)));
        assert!(!input.submit(packet(3, true, true)));
        input.queue.set_decoder_needs_keyframe(false);
        assert!(!input.submit(packet(4, false, false)));
    }
    pub fn cold_decoder_keeps_one_bounded_group_then_resumes_live_limits() {
        let capacity = CAPACITY as u64;
        let start = Instant::now();
        let input = test_input();
        let submit = |sequence, delay_ms| {
            input.queue.submit(QueuedFrame {
                bytes: packet(sequence, sequence == 0, sequence == 0),
                arrival: start + Duration::from_millis(delay_ms),
                keyframe: sequence == 0,
            })
        };
        let initial = || {
            assert_eq!(submit(0, 0), (0, false));
            let first = input.queue.recv(Some(Duration::ZERO)).unwrap();
            input.queue.starting_decoder(first.arrival);
            for sequence in 1..=capacity {
                assert_eq!(submit(sequence, sequence * 1_000 / 60), (0, false));
            }
        };
        initial();
        for sequence in (capacity + 1)..30 {
            assert_eq!(submit(sequence, sequence * 1_000 / 60), (0, false));
        }
        assert_eq!(queued_sequences(&input), (1..30).collect::<Vec<_>>());
        // After catching up, even an immediate burst must use the live limit.
        for sequence in 30..30 + capacity {
            assert_eq!(submit(sequence, 490), (0, false));
        }
        assert_eq!(submit(30 + capacity, 490), (1, true));
        assert_eq!(queued_sequences(&input).len(), CAPACITY);
        initial();
        assert_eq!(submit(capacity + 1, 501), (1, true));
        assert_eq!(queued_sequences(&input).len(), CAPACITY);
        initial();
        let oversized = QueuedFrame {
            bytes: Bytes::from(vec![0; 4 * 1024 * 1024]),
            arrival: start + Duration::from_millis(300),
            keyframe: false,
        };
        assert_eq!(input.queue.submit(oversized), (1, true));
        assert_eq!(queued_sequences(&input).len(), CAPACITY);
        initial();
        assert_eq!(submit(0, 300), (CAPACITY, false));
        assert_eq!(queued_sequences(&input), [0]);
    }

    pub fn overflow_keeps_the_latest_valid_keyframe_and_following_frames() {
        let capacity = CAPACITY as u64;
        for (keyframes, last_sequence) in [(&[0, 5, 12][..], capacity), (&[capacity], capacity + 1)]
        {
            let input = test_input();
            for sequence in 0..=last_sequence {
                let keyframe = keyframes.contains(&sequence);
                input.submit(packet(sequence, keyframe, keyframe));
            }
            let latest_keyframe = *keyframes.last().unwrap();
            assert_eq!(
                input.stats.queue_skipped.load(Ordering::Relaxed),
                latest_keyframe,
                "keyframes at {keyframes:?}"
            );
            assert_eq!(
                queued_sequences(&input),
                (latest_keyframe..=last_sequence).collect::<Vec<_>>(),
                "keyframes at {keyframes:?}"
            );
        }
    }

    pub fn lost_dependencies_require_a_valid_keyframe_even_if_queue_has_space_again() {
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
