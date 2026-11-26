use super::quality::{fit_even_size, resize_frame};
use super::{Source, native_source};
use crate::media::video::validate_dimensions;
use anyhow::{Context, Result};
use campfire_application::capture_catalog::{CaptureJob, PreviewFrame};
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
    result: mpsc::Receiver<Result<PreviewFrame>>,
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
}

impl CaptureJob for PreviewCapture {
    type Output = PreviewFrame;
    type Error = anyhow::Error;

    fn poll(&self) -> Result<Option<Self::Output>> {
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

fn capture(source: Source, mut stopped: watch::Receiver<bool>) -> Result<PreviewFrame> {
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
    let preview = current_frame_preview(frame)?;
    Ok(PreviewFrame {
        width: preview.width(),
        height: preview.height(),
        rgba: preview.into_data(),
    })
}

pub(in crate::media) fn current_frame_preview(frame: Frame) -> Result<convert::Rgba> {
    let size = frame.size();
    validate_dimensions(size.width, size.height)?;
    let preview = resize_frame(frame, fit_even_size(size, PREVIEW_BOUND))?;
    Ok(preview.surface.to_rgba(&convert::Config::default())?)
}

async fn first_frame(source: Source) -> Result<Frame> {
    let mut configuration = moq_video::capture::Config::default();
    configuration.source = native_source(source);
    let mut capture = moq_video::capture::open(&configuration).await?;
    capture.read().await?.context("Источник закрыт")
}

#[cfg(feature = "test-support")]
pub(crate) mod tests {
    use super::*;

    pub fn preview_fits_wide_and_tall_sources_without_enlarging_small_images() {
        assert_eq!(
            fit_even_size(Size::new(3840, 2160), PREVIEW_BOUND),
            Size {
                width: 640,
                height: 360
            }
        );
        assert_eq!(
            fit_even_size(Size::new(1080, 1920), PREVIEW_BOUND),
            Size {
                width: 202,
                height: 360
            }
        );
        assert_eq!(
            fit_even_size(Size::new(320, 180), PREVIEW_BOUND),
            Size {
                width: 320,
                height: 180
            }
        );
    }

    pub fn a_local_frame_is_resized_and_keeps_its_visible_color() -> Result<()> {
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
