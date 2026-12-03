//! Desktop capabilities supplied by the executable at composition time.
use bytes::Bytes;
pub use campfire_application::desktop::{DesktopUi, TalkInput};
use campfire_application::{
    capture_catalog::{CaptureCatalog, CaptureJob, PreviewFrame, ScreenSource, SourceList},
    media_statistics::{PlaybackSample, SourceRates, VideoSummary},
    screen_share::{
        AudioApplicationId, CapturePreparation, CaptureStatus, Error, ScreenAudioSelection,
        ShareQuality, VideoPacketSink,
    },
};
use campfire_networking::session::RoomConnection;
use std::sync::Weak;

pub type AudioScan = Box<
    dyn CaptureJob<Output = campfire_application::devices::AudioDevices, Error = anyhow::Error>,
>;
pub type GraphicsScan = Box<
    dyn CaptureJob<
            Output = Vec<campfire_application::devices::GraphicsAdapter>,
            Error = anyhow::Error,
        >,
>;
pub type Listing = Box<dyn CaptureJob<Output = SourceList<ScreenSource>, Error = anyhow::Error>>;
pub type Preview = Box<dyn CaptureJob<Output = PreviewFrame, Error = anyhow::Error>>;
pub type AudioStart =
    Box<dyn FnOnce() -> Box<dyn campfire_application::screen_share::AudioCaptureStatus>>;
pub type AudioApplicationsResult = Result<SourceList<AudioApplicationId>, Error>;
pub type AudioApplicationsCompletion = std::sync::mpsc::SyncSender<AudioApplicationsResult>;

pub trait Media: Send + Sync + 'static {
    fn scan_audio(&self) -> anyhow::Result<AudioScan>;
    fn scan_graphics(&self) -> anyhow::Result<GraphicsScan>;
    fn list_sources(&self) -> anyhow::Result<Listing>;
    fn supports_preview(&self, source: &ScreenSource) -> bool;
    fn preview(&self, source: ScreenSource) -> anyhow::Result<Preview>;
    fn decode_preview(&self, packet: Bytes) -> anyhow::Result<PreviewFrame>;
    fn uses_audio_application_list(&self) -> bool;
    fn audio_applications(&self) -> Box<dyn AudioApplications>;
    fn room_media(&self) -> Box<dyn RoomMedia>;
    fn prepare_audio(
        &self,
        choice: ScreenAudioSelection,
        source: &ScreenSource,
        audio_window: Option<&str>,
        connection: &RoomConnection,
    ) -> anyhow::Result<AudioStart>;
}

pub(crate) struct Catalog(pub std::sync::Arc<dyn Media>);

impl CaptureCatalog for Catalog {
    type Source = ScreenSource;
    type Error = anyhow::Error;
    type Listing = Listing;
    type Preview = Preview;

    fn list_sources(&self) -> anyhow::Result<Listing> {
        self.0.list_sources()
    }
    fn supports_preview(&self, source: &ScreenSource) -> bool {
        self.0.supports_preview(source)
    }
    fn preview(&self, source: ScreenSource) -> anyhow::Result<Preview> {
        self.0.preview(source)
    }
}

pub trait RoomMedia {
    fn supports_hevc_decode(&self) -> bool {
        false
    }
    fn prepare_video(
        &self,
        source: ScreenSource,
        quality: ShareQuality,
        connection: &RoomConnection,
    ) -> VideoPreparation;
    fn release_idle_encoders(&self);
    fn start_player(&self, peer: &str) -> Box<dyn StreamPlayer>;
    fn remove_frame(&self, peer: &str);
}

pub struct VideoPreparation(pub Box<dyn PreparedVideo>);
impl CapturePreparation for VideoPreparation {
    type Error = anyhow::Error;

    fn ready(&mut self) -> anyhow::Result<bool> {
        self.0.ready()
    }
}

pub trait PreparedVideo: CapturePreparation<Error = anyhow::Error> {
    fn activate(self: Box<Self>) -> Box<dyn VideoCapture>;
}

pub trait VideoCapture: CaptureStatus {
    fn rates(&self) -> SourceRates;
    fn summary(&self) -> VideoSummary;
    fn encoder_backend(&self) -> Option<campfire_application::diagnostics::EncoderBackend>;
}

pub trait StreamPlayer {
    fn sample(&self) -> PlaybackSample;
    fn input(&self) -> Weak<dyn VideoPacketSink>;
    fn take_error(&self) -> Option<campfire_application::playback::DecoderError>;
    fn summary(&self) -> VideoSummary;
}

pub trait AudioApplications {
    fn refresh(&mut self, complete: AudioApplicationsCompletion);
    fn poll(&mut self);
    fn prepare(
        &self,
        selection: AudioApplicationId,
        connection: &RoomConnection,
    ) -> Result<AudioStart, Error>;
}
