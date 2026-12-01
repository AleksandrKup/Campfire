use anyhow::{Context, Result};
use campfire_application::{
    capture_catalog::CaptureJob,
    devices::{AudioDevices, DeviceCatalog, GraphicsAdapter},
};
use std::sync::mpsc::{self, Receiver, TryRecvError};

pub(crate) struct DesktopDeviceCatalog;

pub(crate) struct DeviceScan<T>(Receiver<Result<T>>);

impl DeviceCatalog for DesktopDeviceCatalog {
    type Error = anyhow::Error;
    type AudioScan = DeviceScan<AudioDevices>;
    type GraphicsScan = DeviceScan<Vec<GraphicsAdapter>>;

    fn scan_audio(&self) -> Result<Self::AudioScan> {
        start_scan("campfire-audio-devices", || Ok(campfire_audio::devices()))
    }

    fn scan_graphics(&self) -> Result<Self::GraphicsScan> {
        start_scan(
            "campfire-graphics-adapters",
            campfire_media::video::encoder_options::adapters,
        )
    }
}

fn start_scan<T: Send + 'static>(
    thread_name: &str,
    query: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<DeviceScan<T>> {
    let (sender, receiver) = mpsc::sync_channel(1);
    std::thread::Builder::new()
        .name(thread_name.into())
        .spawn(move || {
            let _ = sender.send(query());
        })
        .context("Не удалось запустить поиск устройств")?;
    Ok(DeviceScan(receiver))
}

impl<T> CaptureJob for DeviceScan<T> {
    type Output = T;
    type Error = anyhow::Error;

    fn poll(&self) -> Result<Option<T>> {
        match self.0.try_recv() {
            Ok(result) => result.map(Some),
            Err(TryRecvError::Empty) => Ok(None),
            Err(TryRecvError::Disconnected) => anyhow::bail!("Поиск устройств прерван"),
        }
    }
}
