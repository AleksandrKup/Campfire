pub use crate::media::stream_statistics::StreamStatistics;
use bytes::Bytes;
use std::{
    sync::{Arc, Mutex, atomic::Ordering, mpsc},
    time::{Duration, Instant},
};

use super::{DecodedVideoFrame, VideoDecoder};
pub struct Player {
    sender: Option<mpsc::SyncSender<(Bytes, Instant)>>,
    latest: Arc<Mutex<Option<Arc<DecodedVideoFrame>>>>,
    pub stats: Arc<StreamStatistics>,
    pub errors: mpsc::Receiver<String>,
    thread: Option<std::thread::JoinHandle<()>>,
}
impl Player {
    pub fn new() -> Self {
        let (sender, receiver) = mpsc::sync_channel::<(Bytes, Instant)>(16);
        let latest = Arc::new(Mutex::new(None));
        let output = latest.clone();
        let stats = Arc::new(StreamStatistics::default());
        let counters = stats.clone();
        let (error_sender, errors) = mpsc::channel();
        let thread = std::thread::spawn(move || {
            let mut decoder = VideoDecoder::new();
            while let Ok((bytes, arrival)) = receiver.recv() {
                if arrival.elapsed() > Duration::from_millis(150) {
                    counters.late_skipped.fetch_add(1, Ordering::Relaxed);
                    decoder.wait_for_keyframe();
                    continue;
                }
                let previous_skips = decoder.skipped_packet_count();
                let decoded = decoder.decode(bytes);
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
            sender: Some(sender),
            latest,
            stats,
            errors,
            thread: Some(thread),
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
        self.sender.take();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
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
            thread: None,
        };
        player.submit(Bytes::from_static(b"first"));
        player.submit(Bytes::from_static(b"second"));
        assert_eq!(player.stats.queue_skipped.load(Ordering::Relaxed), 1);
        assert_eq!(receiver.try_recv().unwrap().0, Bytes::from_static(b"first"));
        assert!(receiver.try_recv().is_err());
    }
}
