use super::Source;
use crate::media::video::validate_dimensions;
use anyhow::{Context, Result};
use moq_video::{Frame, Size, convert};
use std::{sync::mpsc, thread::JoinHandle, time::Duration};
use tokio::sync::watch;

const PREVIEW_BOUND: Size = Size {
    width: 640,
    height: 360,
};
const CAPTURE_TIMEOUT: Duration = Duration::from_secs(5);

pub struct PreviewCapture {
    stop: watch::Sender<bool>,
    worker: Option<JoinHandle<()>>,
    result: mpsc::Receiver<Result<convert::Rgba>>,
}

impl PreviewCapture {
    pub fn start(source: Source) -> Result<Self> {
        let (stop, stopped) = watch::channel(false);
        let (send_result, result) = mpsc::channel();
        let worker = std::thread::Builder::new()
            .name("campfire-share-preview".into())
            .spawn(move || {
                let _ = send_result.send(capture(source, stopped));
            })
            .context("Не удалось запустить предпросмотр")?;
        Ok(Self {
            stop,
            worker: Some(worker),
            result,
        })
    }

    pub fn poll(&self) -> Result<Option<convert::Rgba>> {
        match self.result.try_recv() {
            Ok(result) => result.map(Some),
            Err(mpsc::TryRecvError::Empty) => Ok(None),
            Err(mpsc::TryRecvError::Disconnected) => {
                anyhow::bail!("Предпросмотр прерван")
            }
        }
    }
}

impl Drop for PreviewCapture {
    fn drop(&mut self) {
        let _ = self.stop.send(true);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn capture(source: Source, mut stopped: watch::Receiver<bool>) -> Result<convert::Rgba> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let frame = runtime.block_on(async {
        tokio::select! {
            biased;
            _ = stopped.changed() => anyhow::bail!("Предпросмотр отменён"),
            result = tokio::time::timeout(CAPTURE_TIMEOUT, first_frame(source)) => {
                result.context("Источник не передал кадр предпросмотра вовремя")?
            }
        }
    })?;
    current_frame_preview(frame)
}

fn current_frame_preview(frame: Frame) -> Result<convert::Rgba> {
    let size = frame.size();
    validate_dimensions(size.width, size.height)?;
    let thumbnail = preview_size(size);
    let preview = if thumbnail == size {
        frame
    } else {
        frame.resize(thumbnail, &Default::default())?
    };
    Ok(preview.surface.to_rgba(&convert::Config::default())?)
}

async fn first_frame(source: Source) -> Result<Frame> {
    let mut configuration = moq_video::capture::Config::default();
    configuration.source = source;
    let mut capture = moq_video::capture::open(&configuration).await?;
    capture.read().await?.context("Источник закрыт")
}

fn preview_size(size: Size) -> Size {
    let scale = (f64::from(PREVIEW_BOUND.width) / f64::from(size.width))
        .min(f64::from(PREVIEW_BOUND.height) / f64::from(size.height))
        .min(1.0);
    let scaled_dimension = |dimension| (f64::from(dimension) * scale).floor().max(2.0) as u32 & !1;
    Size {
        width: scaled_dimension(size.width),
        height: scaled_dimension(size.height),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_fits_wide_and_tall_sources_without_enlarging_small_images() {
        assert_eq!(
            preview_size(Size {
                width: 3840,
                height: 2160
            }),
            Size {
                width: 640,
                height: 360
            }
        );
        assert_eq!(
            preview_size(Size {
                width: 1080,
                height: 1920
            }),
            Size {
                width: 202,
                height: 360
            }
        );
        assert_eq!(
            preview_size(Size {
                width: 320,
                height: 180
            }),
            Size {
                width: 320,
                height: 180
            }
        );
    }

    #[test]
    fn a_local_frame_is_resized_and_keeps_its_visible_color() -> Result<()> {
        let size = Size {
            width: 1280,
            height: 720,
        };
        let rgba = [235, 25, 20, 255].repeat((size.width * size.height) as usize);
        let surface = moq_video::Surface::rgba(&rgba, size)?;
        let frame = Frame::new(surface, moq_net::Timestamp::from_micros(0)?);
        let preview = current_frame_preview(frame)?;
        assert_eq!(preview.size(), PREVIEW_BOUND);
        assert_eq!(preview.data().len(), 640 * 360 * 4);
        let [red, green, blue, alpha]: [u8; 4] = preview.data()[0..4].try_into().unwrap();
        assert!(red > 200 && green < 50 && blue < 50 && alpha == 255);
        Ok(())
    }
}
