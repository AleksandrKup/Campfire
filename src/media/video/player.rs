use crate::media::codec_workers::{CodecTask, CodecWorkers};
pub use crate::media::stream_statistics::StreamStatistics;
use bytes::Bytes;
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

use super::DecodedVideoFrame;
#[cfg(windows)]
use crate::media::codec_process::PresentationDevices;
use crate::media::codec_process::{Control, RemoteDecoder};
mod playout;
use playout::Playout;

#[derive(Default)]
pub(crate) struct PlayerWorkers {
    threads: Arc<CodecWorkers<()>>,
    #[cfg(windows)]
    presentation_devices: Arc<PresentationDevices>,
}

impl PlayerWorkers {
    pub(crate) fn release_idle(&self) {
        self.threads.release_idle();
    }
}

pub struct Player {
    input: Option<Arc<PlayerInput>>,
    playout: Arc<Mutex<Playout<Arc<DecodedVideoFrame>>>>,
    pub stats: Arc<StreamStatistics>,
    pub errors: mpsc::Receiver<String>,
    stopped: Arc<AtomicBool>,
    process: Control,
    task: Option<CodecTask<()>>,
}

pub(crate) struct PlayerInput {
    sender: mpsc::SyncSender<(Bytes, Instant)>,
    stats: Arc<StreamStatistics>,
}

impl PlayerInput {
    pub(crate) fn submit(&self, bytes: Bytes) {
        self.stats.record_packet(bytes.len());
        if let Err(mpsc::TrySendError::Full(_)) = self.sender.try_send((bytes, Instant::now())) {
            self.stats.queue_skipped.fetch_add(1, Ordering::Relaxed);
        }
    }
}
impl Player {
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
        let (sender, receiver) = mpsc::sync_channel::<(Bytes, Instant)>(16);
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
                let message = if decoder.is_some() {
                    match receiver.recv_timeout(crate::media::codec_workers::CODEC_IDLE_TIMEOUT) {
                        Ok(packet) => Some(packet),
                        Err(mpsc::RecvTimeoutError::Timeout) => {
                            decoder.take();
                            continue;
                        }
                        Err(mpsc::RecvTimeoutError::Disconnected) => None,
                    }
                } else {
                    receiver.recv().ok()
                };
                let Some((bytes, arrival)) = message else {
                    break;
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
                        if !super::EncodedVideoPacket::parse(bytes.clone())?.keyframe {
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
                sender,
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
    pub(crate) fn take_due(
        &self,
        now: Instant,
    ) -> (Option<Arc<DecodedVideoFrame>>, Option<Duration>) {
        let (frame, skipped, next) = self.playout.lock().unwrap().take_due(now);
        self.stats
            .presentation_skipped
            .fetch_add(skipped as u64, Ordering::Relaxed);
        (frame, next)
    }

    #[cfg(test)]
    pub fn take_latest(&self) -> Option<Arc<DecodedVideoFrame>> {
        self.take_due(Instant::now()).0
    }
}
impl Drop for Player {
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::Release);
        self.input.take();
        self.process.stop();
        self.task.take();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn full_decoder_queue_counts_only_rejected_packets() {
        let (sender, receiver) = mpsc::sync_channel(1);
        let (_, errors) = mpsc::channel();
        let stats = Arc::new(StreamStatistics::default());
        let player = Player {
            input: Some(Arc::new(PlayerInput {
                sender,
                stats: stats.clone(),
            })),
            playout: Arc::new(Mutex::new(Playout::new())),
            stats,
            errors,
            stopped: Arc::new(AtomicBool::new(false)),
            process: Control::default(),
            task: None,
        };
        player.submit(Bytes::from_static(b"first"));
        player.submit(Bytes::from_static(b"second"));
        assert_eq!(player.stats.queue_skipped.load(Ordering::Relaxed), 1);
        assert_eq!(receiver.try_recv().unwrap().0, Bytes::from_static(b"first"));
        assert!(receiver.try_recv().is_err());
    }
}
