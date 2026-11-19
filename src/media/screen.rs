use crate::media::video::{
    EncodedVideoPacket, StreamStatistics, VideoEncoder, validate_dimensions,
};
use anyhow::{Context, Result};
use bytes::Bytes;
use std::sync::{Arc, atomic::Ordering, mpsc};
use tokio::sync::{oneshot, watch};

mod preview;
pub use preview::PreviewCapture;

pub type Source = moq_video::capture::Source;
pub fn sources() -> Result<Vec<(String, Source)>> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    runtime.block_on(async {
        let mut result = vec![];
        for (index, display) in moq_video::capture::displays()
            .await?
            .into_iter()
            .enumerate()
        {
            result.push((
                format!("Экран {} · {}×{}", index + 1, display.width, display.height),
                display.source(),
            ));
        }
        for window in moq_video::capture::windows().await? {
            if !window.title.is_empty() {
                result.push((format!("Окно: {}", window.title), window.source()));
            }
        }
        Ok(result)
    })
}
pub struct Sharing {
    stop: watch::Sender<bool>,
    thread: Option<std::thread::JoinHandle<()>>,
    pub errors: mpsc::Receiver<String>,
    pub stats: Arc<StreamStatistics>,
}

pub struct PendingSharing {
    sharing: Sharing,
    ready: oneshot::Receiver<()>,
    activate: oneshot::Sender<()>,
}

impl PendingSharing {
    pub fn ready(&mut self) -> Result<bool> {
        if let Ok(error) = self.sharing.errors.try_recv() {
            anyhow::bail!("{error}");
        }
        match self.ready.try_recv() {
            Ok(()) => Ok(true),
            Err(oneshot::error::TryRecvError::Empty) => Ok(false),
            Err(oneshot::error::TryRecvError::Closed) => {
                anyhow::bail!("Не удалось подготовить источник трансляции")
            }
        }
    }

    pub fn activate(self) -> Sharing {
        let _ = self.activate.send(());
        self.sharing
    }
}

struct AwaitingActivation {
    ready: oneshot::Sender<()>,
    activate: oneshot::Receiver<()>,
}

impl AwaitingActivation {
    async fn wait(self, stopped: &mut watch::Receiver<bool>) -> bool {
        if self.ready.send(()).is_err() {
            return false;
        }
        tokio::select! {
            biased;
            _ = stopped.changed() => false,
            result = self.activate => result.is_ok(),
        }
    }
}

impl Sharing {
    pub fn prepare(
        source: Source,
        sender: tokio::sync::mpsc::Sender<Bytes>,
        frames_per_second: u32,
        megabits_per_second: u32,
    ) -> PendingSharing {
        let (stop, mut stopped) = watch::channel(false);
        let (report_ready, ready) = oneshot::channel();
        let (activate, wait_for_activation) = oneshot::channel();
        let (error_sender, errors) = mpsc::channel();
        let stats = Arc::new(StreamStatistics::default());
        let counters = stats.clone();
        let thread = std::thread::spawn(move || {
            let result = (|| -> Result<()> {
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()?;
                runtime.block_on(async {
                    let mut waiting = Some(AwaitingActivation {
                        ready: report_ready,
                        activate: wait_for_activation,
                    });
                    let mut config = moq_video::capture::Config::default();
                    config.source = source;
                    config.framerate = Some(moq_video::Rate::new(frames_per_second, 1)?);
                    // No width/height override: capture and encode the source at its native size.
                    loop {
                        let mut capture = tokio::select! {
                            _=stopped.changed() => return Ok(()),
                            capture=moq_video::capture::open(&config) => capture?,
                        };
                        let (width, height) = (capture.width(), capture.height());
                        validate_dimensions(width, height)?;
                        let mut encoder = Some(VideoEncoder::new(
                            width,
                            height,
                            frames_per_second,
                            megabits_per_second,
                        )?);
                        counters.width.store(width.into(), Ordering::Relaxed);
                        counters.height.store(height.into(), Ordering::Relaxed);
                        while let Some(mut active_encoder) = encoder.take() {
                            let frame = tokio::select! {
                                _=stopped.changed() => return Ok(()),
                                frame=capture.read() => frame?,
                            };
                            let packets = if let Some(frame) = frame {
                                anyhow::ensure!(
                                    frame.size().width == width && frame.size().height == height,
                                    "Размер источника изменился"
                                );
                                let packets = active_encoder.encode(&frame)?;
                                encoder = Some(active_encoder);
                                packets
                            } else {
                                active_encoder.flush()?
                            };
                            for packet in packets {
                                if waiting.is_some() {
                                    if !EncodedVideoPacket::parse(packet.clone())?.keyframe {
                                        continue;
                                    }
                                    if let Some(activation) = waiting.take()
                                        && !activation.wait(&mut stopped).await
                                    {
                                        return Ok(());
                                    }
                                }
                                let length = packet.len();
                                tokio::select! {
                                    biased;
                                    _=stopped.changed() => return Ok(()),
                                    result=sender.send(packet) => {
                                        result.context("Трансляция отключена")?;
                                    }
                                }
                                counters.record_packet(length);
                                counters.record_frame(width, height);
                            }
                        }
                        // A resized source is reopened at its new native geometry.
                    }
                })
            })();
            if let Err(error) = result {
                eprintln!("capture: {error:#}");
                let _ = error_sender.send(error.to_string());
            }
        });
        PendingSharing {
            sharing: Self {
                stop,
                thread: Some(thread),
                errors,
                stats,
            },
            ready,
            activate,
        }
    }
}
impl Drop for Sharing {
    fn drop(&mut self) {
        let _ = self.stop.send(true);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_ready_source_waits_for_activation_and_can_still_be_cancelled() {
        for activate_source in [true, false] {
            let (stop, mut stopped) = watch::channel(false);
            let (report_ready, ready) = oneshot::channel();
            let (activate, wait_for_activation) = oneshot::channel();
            let candidate = AwaitingActivation {
                ready: report_ready,
                activate: wait_for_activation,
            };
            let worker = tokio::spawn(async move { candidate.wait(&mut stopped).await });
            ready.await.unwrap();
            assert!(!worker.is_finished());
            if activate_source {
                activate.send(()).unwrap();
            } else {
                stop.send(true).unwrap();
            }
            assert_eq!(worker.await.unwrap(), activate_source);
        }
    }
}
