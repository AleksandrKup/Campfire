use crate::video::{StreamStatistics, VideoEncoder, validate_dimensions};
use anyhow::{Context, Result};
use bytes::Bytes;
use std::{
    sync::{Arc, atomic::Ordering, mpsc},
    time::{Duration, Instant},
};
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
    stop: tokio::sync::watch::Sender<bool>,
    thread: Option<std::thread::JoinHandle<()>>,
    pub errors: mpsc::Receiver<String>,
    pub stats: Arc<StreamStatistics>,
}
impl Sharing {
    pub fn start(
        source: Source,
        sender: tokio::sync::mpsc::Sender<Bytes>,
        frames_per_second: u32,
        megabits_per_second: u32,
    ) -> Self {
        let (stop, mut stopped) = tokio::sync::watch::channel(false);
        let (error_sender, errors) = mpsc::channel();
        let stats = Arc::new(StreamStatistics::default());
        let counters = stats.clone();
        let thread = std::thread::spawn(move || {
            let result = (|| -> Result<()> {
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()?;
                runtime.block_on(async {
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
                        let mut encoder = VideoEncoder::new(
                            width,
                            height,
                            frames_per_second,
                            megabits_per_second,
                        )?;
                        counters.width.store(width.into(), Ordering::Relaxed);
                        counters.height.store(height.into(), Ordering::Relaxed);
                        let mut interval = Instant::now();
                        let mut count = 0u64;
                        loop {
                            let frame = tokio::select! {
                                _=stopped.changed() => return Ok(()),
                                frame=capture.read() => frame?,
                            };
                            let Some(frame) = frame else {
                                break;
                            };
                            anyhow::ensure!(
                                frame.size().width == width && frame.size().height == height,
                                "Размер источника изменился"
                            );
                            for packet in encoder.encode(&frame)? {
                                tokio::select! {
                                    _=stopped.changed() => return Ok(()),
                                    result=sender.send(packet) => {
                                        result.context("Трансляция отключена")?;
                                    }
                                }
                                count += 1;
                                counters.frames.fetch_add(1, Ordering::Relaxed);
                            }
                            if interval.elapsed() >= Duration::from_secs(1) {
                                counters.frames_per_second.store(
                                    (count as f64 / interval.elapsed().as_secs_f64()).round()
                                        as u64,
                                    Ordering::Relaxed,
                                );
                                count = 0;
                                interval = Instant::now();
                            }
                        }
                        for packet in encoder.flush()? {
                            tokio::select! {
                                _=stopped.changed() => return Ok(()),
                                result=sender.send(packet) => {
                                    result?;
                                }
                            }
                        }
                        // A resized source is reopened at its new native geometry.
                    }
                })
            })();
            if let Err(error) = result {
                eprintln!("capture: {error:#}");
                let _ = error_sender.send(format!("Не удалось продолжить трансляцию: {error}"));
            }
        });
        Self {
            stop,
            thread: Some(thread),
            errors,
            stats,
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
