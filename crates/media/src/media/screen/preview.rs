use super::quality::{fit_even_size, resize_frame};
use super::{Source, native_source};
use crate::media::codec_process::{CaptureSource, Client, Command, Control, Reply};
use crate::media::video::validate_dimensions;
use anyhow::{Context, Result, ensure};
use campfire_application::capture_catalog::{CaptureJob, PreviewFrame};
use moq_video::{Frame, Size, convert};
use std::{sync::mpsc, thread::JoinHandle, time::Duration};

const PREVIEW_BOUND: Size = Size {
    width: 640,
    height: 360,
};
const CAPTURE_TIMEOUT: Duration = Duration::from_secs(5);

pub(super) struct PreviewCapture {
    control: Control,
    worker: Option<JoinHandle<()>>,
    result: mpsc::Receiver<Result<PreviewFrame>>,
}

impl PreviewCapture {
    #[cfg(all(feature = "test-support", windows))]
    pub(super) fn worker_id(&self) -> Option<u32> {
        self.control.worker_id()
    }

    pub(super) fn start(source: Source) -> Result<Self> {
        let control = Control::default();
        let worker_control = control.clone();
        let (send_result, result) = mpsc::channel();
        let worker = std::thread::Builder::new()
            .name("campfire-share-preview".into())
            .spawn(move || {
                let result = capture_remote(source, &worker_control);
                let _ = send_result.send(result);
            })
            .context("Не удалось запустить предпросмотр")?;
        Ok(Self {
            control,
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
        // Runs on the workspace controller, not the GUI thread. Closing the job
        // also releases a WGC/driver call that never completes its first frame.
        self.control.stop();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn capture_remote(source: Source, control: &Control) -> Result<PreviewFrame> {
    let source = match source {
        Source::Display(id) => CaptureSource::Display(id),
        Source::Window(id) => CaptureSource::Window(id),
    };
    let mut client = Client::start(control)?;
    let (reply, rgba) = client.call(&Command::CapturePreview(source), &[])?;
    let Reply::Preview { width, height } = reply else {
        anyhow::bail!("Неверный ответ предпросмотра");
    };
    ensure!(
        (1..=PREVIEW_BOUND.width).contains(&width)
            && (1..=PREVIEW_BOUND.height).contains(&height)
            && rgba.len() == width as usize * height as usize * 4,
        "Некорректный размер предпросмотра"
    );
    // Drop the worker before publishing the result: its static D3D11 scaler
    // cache must not accumulate capture devices in the long-lived GUI process.
    drop(client);
    Ok(PreviewFrame {
        width,
        height,
        rgba,
    })
}

pub(in crate::media) fn capture_in_worker(source: CaptureSource) -> Result<PreviewFrame> {
    let source = match source {
        CaptureSource::Display(id) => Source::Display(id),
        CaptureSource::Window(id) => Source::Window(id),
    };
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let frame = runtime.block_on(async {
        tokio::time::timeout(CAPTURE_TIMEOUT, first_frame(source))
            .await
            .context("Источник не передал кадр предпросмотра вовремя")?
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

    pub fn a_local_frame_is_resized_and_keeps_its_visible_color() -> Result<()> {
        for (source, expected) in [
            (Size::new(3840, 2160), PREVIEW_BOUND),
            (Size::new(1080, 1920), Size::new(202, 360)),
            (Size::new(320, 180), Size::new(320, 180)),
        ] {
            assert_eq!(fit_even_size(source, PREVIEW_BOUND), expected);
        }

        let size = Size::new(1280, 720);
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
