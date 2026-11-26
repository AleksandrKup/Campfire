//! Desktop capabilities supplied by the executable at composition time.
use bytes::Bytes;
use campfire_application::{
    capture_catalog::{CaptureCatalog, CaptureJob, PreviewFrame, ScreenSource, SourceList},
    chat::MediaKind,
    media_statistics::VideoSummary,
    profile::preferences::TalkShortcut,
    screen_share::{
        AudioApplicationId, CapturePreparation, CaptureStatus, Error, ScreenAudioSelection,
        ShareQuality, VideoPacketSink,
    },
};
use campfire_networking::session::RoomConnection;
use std::{
    path::{Path, PathBuf},
    sync::Weak,
    time::Instant,
};

pub type AudioScan = Box<
    dyn CaptureJob<Output = campfire_application::devices::AudioDevices, Error = anyhow::Error>,
>;
pub type Listing = Box<dyn CaptureJob<Output = SourceList<ScreenSource>, Error = anyhow::Error>>;
pub type Preview = Box<dyn CaptureJob<Output = PreviewFrame, Error = anyhow::Error>>;
pub type AudioStart = Box<dyn FnOnce() -> Box<dyn CaptureStatus>>;
pub type AudioApplicationsResult = Result<SourceList<AudioApplicationId>, Error>;
pub type AudioApplicationsCompletion = std::sync::mpsc::SyncSender<AudioApplicationsResult>;

pub trait Media: Send + Sync + 'static {
    fn scan_audio(&self) -> anyhow::Result<AudioScan>;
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
    fn prepare_video(
        &self,
        source: ScreenSource,
        quality: ShareQuality,
        connection: &RoomConnection,
    ) -> VideoPreparation;
    fn release_idle_encoders(&self);
    fn start_player(&self) -> Box<dyn StreamPlayer>;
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
    fn summary(&self) -> VideoSummary;
}

pub trait StreamPlayer {
    fn input(&self) -> Weak<dyn VideoPacketSink>;
    fn present_due(&self, peer: &str, now: Instant);
    fn take_error(&self) -> Option<String>;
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

pub trait TalkInput {
    fn pressed(&mut self, shortcut: TalkShortcut) -> bool;
    fn release(&mut self);
}

pub trait DesktopUi: Send + Sync + 'static {
    fn talk_input(&self) -> Box<dyn TalkInput>;
    fn select_language(&self, code: &str);
    fn pick_attachments(&self) -> Vec<PathBuf>;
    fn pick_avatar(&self) -> Option<PathBuf>;
    fn pick_backup(&self, directory: &Path) -> Option<PathBuf>;
    fn chat_media_caption(&self, text: &str, kind: MediaKind, name: &str) -> Option<String>;
    fn files_caption(&self, count: usize) -> String;
    fn image_caption(&self) -> String;
    fn incoming_call_caption(&self, name: &str) -> String;
}
