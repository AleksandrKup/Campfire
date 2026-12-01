use crate::capture_catalog::CaptureJob;
use serde::Serialize;

pub struct AudioDevice {
    pub id: String,
    pub name: String,
}

#[derive(Default)]
pub struct AudioDevices {
    pub inputs: Vec<AudioDevice>,
    pub outputs: Vec<AudioDevice>,
}

#[derive(Clone, Debug, Serialize)]
pub struct GraphicsAdapter {
    pub name: String,
    pub dedicated_mebibytes: u64,
    pub software: bool,
}

/// Device scans are requested by the UI and completed on a worker.
pub trait DeviceCatalog {
    type Error;
    type AudioScan: CaptureJob<Output = AudioDevices, Error = Self::Error>;
    type GraphicsScan: CaptureJob<Output = Vec<GraphicsAdapter>, Error = Self::Error>;

    fn scan_audio(&self) -> Result<Self::AudioScan, Self::Error>;
    fn scan_graphics(&self) -> Result<Self::GraphicsScan, Self::Error>;
}

/// A discoverable application with sound. The adapter owns its process identity.
pub trait ScreenAudioApplication {
    type Preparation;
    type Error;

    fn name(&self) -> Option<&str>;
    fn process_id(&self) -> u32;
    fn prepare(&self) -> Result<Self::Preparation, Self::Error>;
}

pub trait ScreenAudioCatalog {
    type Application: ScreenAudioApplication;
    type Error;
    type Scan: CaptureJob<Output = Vec<Self::Application>, Error = Self::Error>;

    fn scan(&self, wake: impl FnOnce() + Send + 'static) -> Result<Self::Scan, Self::Error>;
}
