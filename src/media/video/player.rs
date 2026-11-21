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
    sender: Option<mpsc::SyncSender<(Bytes, Instant)>>,
    latest: Arc<Mutex<Option<Arc<DecodedVideoFrame>>>>,
    pub stats: Arc<StreamStatistics>,
    pub errors: mpsc::Receiver<String>,
    stopped: Arc<AtomicBool>,
    process: Control,
    task: Option<CodecTask<()>>,
}
impl Player {
    #[cfg(test)]
    pub fn new() -> Self {
        Self::with_workers(&PlayerWorkers::default())
    }

    pub(crate) fn with_workers(workers: &PlayerWorkers) -> Self {
        let (sender, receiver) = mpsc::sync_channel::<(Bytes, Instant)>(16);
        let latest = Arc::new(Mutex::new(None));
        let output = latest.clone();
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
                if arrival.elapsed() > Duration::from_millis(150) {
                    counters.late_skipped.fetch_add(1, Ordering::Relaxed);
                    wait_for_keyframe = true;
                    continue;
                }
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
                        counters
                            .keyframe_skipped
                            .fetch_add(decoded.skipped, Ordering::Relaxed);
                        if let Some(frame) = decoded.frame {
                            for _ in 0..decoded.frames {
                                counters
                                    .record_frame(frame.surface.width(), frame.surface.height());
                            }
                            let replaced = output.lock().unwrap().replace(frame).is_some();
                            counters.presentation_skipped.fetch_add(
                                decoded.frames.saturating_sub(1) as u64 + u64::from(replaced),
                                Ordering::Relaxed,
                            );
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
            output.lock().unwrap().take();
        });
        Self {
            sender: Some(sender),
            latest,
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
    pub fn submit(&self, bytes: Bytes) {
        self.stats.record_packet(bytes.len());
        if let Some(sender) = &self.sender
            && matches!(
                sender.try_send((bytes, Instant::now())),
                Err(mpsc::TrySendError::Full(_))
            )
        {
            self.stats.queue_skipped.fetch_add(1, Ordering::Relaxed);
        }
    }
    pub fn take_latest(&self) -> Option<Arc<DecodedVideoFrame>> {
        self.latest.lock().unwrap().take()
    }
}
impl Drop for Player {
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::Release);
        self.sender.take();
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
        let player = Player {
            sender: Some(sender),
            latest: Arc::new(Mutex::new(None)),
            stats: Arc::new(StreamStatistics::default()),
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
