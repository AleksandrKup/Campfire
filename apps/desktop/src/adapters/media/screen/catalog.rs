use super::{PreviewCapture, Source, sources, supports_preview};
use anyhow::{Context, Result};
use campfire_application::capture_catalog::{CaptureCatalog, CaptureJob, PreviewFrame, SourceList};
use std::sync::mpsc;

pub(crate) struct DesktopCaptureCatalog;

pub(crate) struct ListSources(mpsc::Receiver<Result<SourceList<Source>>>);

impl CaptureCatalog for DesktopCaptureCatalog {
    type Source = Source;
    type Error = anyhow::Error;
    type Listing = ListSources;
    type Preview = Box<dyn CaptureJob<Output = PreviewFrame, Error = anyhow::Error>>;

    fn list_sources(&self) -> Result<Self::Listing> {
        let (sender, receiver) = mpsc::channel();
        std::thread::Builder::new()
            .name("campfire-capture-sources".into())
            .spawn(move || {
                let _ = sender.send(sources());
            })
            .context("Не удалось запустить поиск источников трансляции")?;
        Ok(ListSources(receiver))
    }

    fn supports_preview(&self, source: &Source) -> bool {
        supports_preview(source)
    }

    fn preview(&self, source: Source) -> Result<Self::Preview> {
        Ok(Box::new(PreviewCapture::start(source)?))
    }
}

impl CaptureJob for ListSources {
    type Output = SourceList<Source>;
    type Error = anyhow::Error;

    fn poll(&self) -> Result<Option<Self::Output>> {
        match self.0.try_recv() {
            Ok(result) => result.map(Some),
            Err(mpsc::TryRecvError::Empty) => Ok(None),
            Err(mpsc::TryRecvError::Disconnected) => anyhow::bail!("Поиск источников прерван"),
        }
    }
}
