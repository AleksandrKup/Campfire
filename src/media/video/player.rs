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

use super::codec::ReusableDecoder;
use super::{DecodedVideoFrame, VideoDecoder};
pub struct Player {
    sender: Option<mpsc::SyncSender<(Bytes, Instant)>>,
    latest: Arc<Mutex<Option<Arc<DecodedVideoFrame>>>>,
    pub stats: Arc<StreamStatistics>,
    pub errors: mpsc::Receiver<String>,
    stopped: Arc<AtomicBool>,
    task: Option<CodecTask<ReusableDecoder>>,
}
impl Player {
    #[cfg(test)]
    pub fn new() -> Self {
        Self::with_workers(&Arc::new(CodecWorkers::default()))
    }

    pub(crate) fn with_workers(workers: &Arc<CodecWorkers<ReusableDecoder>>) -> Self {
        let (sender, receiver) = mpsc::sync_channel::<(Bytes, Instant)>(16);
        let latest = Arc::new(Mutex::new(None));
        let output = latest.clone();
        let stats = Arc::new(StreamStatistics::default());
        let counters = stats.clone();
        let (error_sender, errors) = mpsc::channel();
        let stopped = Arc::new(AtomicBool::new(false));
        let stop_requested = stopped.clone();
        let task = workers.start(move |idle| {
            let mut decoder = VideoDecoder::new();
            while let Some((bytes, arrival)) = idle.receive(&receiver) {
                if stop_requested.load(Ordering::Acquire) {
                    break;
                }
                if arrival.elapsed() > Duration::from_millis(150) {
                    counters.late_skipped.fetch_add(1, Ordering::Relaxed);
                    decoder.wait_for_keyframe();
                    continue;
                }
                let previous_skips = decoder.skipped_packet_count();
                let decoded = decoder.decode_packet(bytes, Some(idle));
                counters.keyframe_skipped.fetch_add(
                    decoder
                        .skipped_packet_count()
                        .saturating_sub(previous_skips),
                    Ordering::Relaxed,
                );
                match decoded {
                    Ok(frames) => {
                        for frame in frames {
                            counters.record_frame(frame.surface.width(), frame.surface.height());
                            if output.lock().unwrap().replace(frame).is_some() {
                                counters
                                    .presentation_skipped
                                    .fetch_add(1, Ordering::Relaxed);
                            }
                        }
                    }
                    Err(error) => {
                        counters.decode_errors.fetch_add(1, Ordering::Relaxed);
                        decoder = VideoDecoder::new();
                        idle.clear();
                        eprintln!("video decode: {error:#}");
                        let _ = error_sender.send(
                            "Не удалось прочитать видеопоток. Ожидаем следующий ключевой кадр"
                                .into(),
                        );
                    }
                }
            }
            output.lock().unwrap().take();
            decoder.park(idle);
        });
        Self {
            sender: Some(sender),
            latest,
            stats,
            errors,
            stopped,
            task: Some(task),
        }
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
            task: None,
        };
        player.submit(Bytes::from_static(b"first"));
        player.submit(Bytes::from_static(b"second"));
        assert_eq!(player.stats.queue_skipped.load(Ordering::Relaxed), 1);
        assert_eq!(receiver.try_recv().unwrap().0, Bytes::from_static(b"first"));
        assert!(receiver.try_recv().is_err());
    }
}
