//! Preparation of a replacement capture runs separately from active producers.

use crate::{
    capture_catalog::{PreviewFrame, ScreenSource, SourceList},
    devices::GraphicsAdapter,
    media_statistics::{SourceRates, VideoSummary, ViewerReport, ViewerSample},
    session::{QueueUnavailable, SessionId},
};
use bytes::Bytes;
use std::time::Instant;

/// Transfer ownership of an encoded frame into the decoder's bounded queue.
/// Return true to request a fresh keyframe after dropping dependent frames.
pub trait VideoPacketSink: Send + Sync {
    fn submit(&self, packet: Bytes) -> bool;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameDimensions {
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShareResolution {
    #[default]
    Original,
    QuadHd,
    FullHd,
    Hd,
}

impl ShareResolution {
    pub const OPTIONS: [Self; 4] = [Self::Original, Self::QuadHd, Self::FullHd, Self::Hd];

    pub fn maximum_size(self) -> Option<FrameDimensions> {
        let (width, height) = match self {
            Self::Original => return None,
            Self::QuadHd => (2560, 1440),
            Self::FullHd => (1920, 1080),
            Self::Hd => (1280, 720),
        };
        Some(FrameDimensions { width, height })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ShareQuality {
    pub encoder: EncoderMode,
    pub resolution: ShareResolution,
    pub frames_per_second: u32,
    #[serde(default)]
    pub minimum_bitrate_mbps: u32,
    #[serde(rename = "megabits_per_second")]
    pub bitrate_limit_mbps: Option<u32>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ScreenAudioSelection {
    #[default]
    FollowVideo,
    AllApplications,
    OtherWindow,
}

#[derive(Clone, Debug)]
pub struct StartRequest {
    pub source: ScreenSource,
    pub quality: ShareQuality,
    pub audio: Option<ScreenAudioSelection>,
    pub audio_window: Option<String>,
    pub audio_application: Option<AudioApplicationId>,
}

/// Identifies an application in the current audio source scan.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AudioApplicationId {
    pub revision: u64,
    pub index: usize,
}

/// Applied in request order by the owner of the monitored stream. The UI can
/// issue another click or save a slider edit before receiving a new snapshot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MuteChange {
    Keep,
    Toggle,
}

impl MuteChange {
    pub fn apply(self, muted: bool) -> bool {
        match self {
            Self::Keep => muted,
            Self::Toggle => !muted,
        }
    }
}

#[derive(Clone, Debug)]
pub enum Request {
    Start(StartRequest),
    Stop,
    Monitor {
        peer: String,
        enabled: bool,
    },
    StopMonitoring,
    /// Window visibility only. Does not change the saved monitoring preference.
    LocalPreviewVisible(bool),
    PreviewVolume {
        peer: String,
        volume: u16,
    },
    SetVolume {
        peer: String,
        volume: u16,
        mute: MuteChange,
    },
}

#[derive(Clone, Debug)]
pub enum Preview {
    Local(ScreenSource),
    Remote { session: SessionId, peer: String },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    AudioPlayback,
    Catalog,
    GraphicsAdapters,
    Preview,
    Timeout,
    Capture,
    PermissionDenied,
    Encoder,
    CodecCompatibility,
    Audio,
    NotConnected,
    Queue(QueueUnavailable),
    Save,
}

/// Failure while opening the source or preparing the first encoded frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum CaptureFailure {
    Source,
    PermissionDenied,
    Encoder,
    CodecCompatibility,
}

/// The adapter keeps its diagnostic while the UI localizes the typed cause.
#[derive(Debug)]
pub struct CaptureError {
    pub cause: CaptureFailure,
    pub detail: String,
}

impl std::fmt::Display for CaptureError {
    fn fmt(&self, output: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        output.write_str(&self.detail)
    }
}

impl std::error::Error for CaptureError {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outgoing {
    Idle,
    Starting,
    Live {
        video: VideoSummary,
        viewers: usize,
        rates: SourceRates,
        capture_audio_drops: u64,
        network_audio_drops: u64,
        audio: bool,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Incoming {
    pub decoded: VideoSummary,
    pub source: Option<SourceRates>,
    pub diagnostics: ViewerSample,
    pub peer: String,
    pub local: bool,
    pub volume: u16,
    pub muted: bool,
    pub audio_available: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    Outgoing(Outgoing),
    Incoming(Incoming),
    ViewerReports(Vec<ViewerReport>),
    MonitorStopped(String),
    MonitorFailed { peer: String, error: Error },
    Failed(Error),
}

/// Discovery, preview and sharing run through the desktop workspace worker.
pub trait Workspace {
    fn refresh_share_sources(&mut self) -> Result<(), Error>;
    fn poll_share_sources(&mut self) -> Option<Result<SourceList<ScreenSource>, Error>>;
    fn scan_graphics_adapters(&mut self) -> Result<(), Error>;
    fn poll_graphics_adapters(&mut self) -> Option<Result<Vec<GraphicsAdapter>, Error>>;
    fn supports_share_preview(&self, source: &ScreenSource) -> bool;
    fn request_share_preview(&mut self, preview: Preview) -> Result<(), Error>;
    fn poll_share_preview(&mut self) -> Option<Result<PreviewFrame, Error>>;
    fn cancel_share_preview(&mut self);
    fn uses_audio_application_list(&self) -> bool;
    fn refresh_share_audio_applications(&mut self) -> Result<(), Error>;
    fn poll_share_audio_applications(
        &mut self,
    ) -> Option<Result<SourceList<AudioApplicationId>, Error>>;
    fn screen_share(&mut self, session: SessionId, request: Request) -> Result<(), Error>;
}

impl ScreenAudioSelection {
    pub const ALL: [Self; 3] = [Self::FollowVideo, Self::AllApplications, Self::OtherWindow];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Preferences {
    pub quality: ShareQuality,
    pub audio_enabled: bool,
    pub audio_source: ScreenAudioSelection,
}

/// Read the next failure without blocking the GUI or accessing the worker queue.
pub trait CaptureStatus {
    fn take_capture_error(&self) -> Option<String>;
}

pub trait AudioCaptureStatus: CaptureStatus {
    fn dropped_packets(&self) -> u64;
}

pub trait CapturePreparation {
    type Error;

    fn ready(&mut self) -> Result<bool, Self::Error>;
}

pub enum Readiness<Error> {
    Waiting,
    Ready,
    TimedOut,
    Failed(Error),
}

pub struct PendingShare<Preparation> {
    preparation: Preparation,
    deadline: Instant,
    prepared: bool,
}

impl<Preparation: CapturePreparation> PendingShare<Preparation> {
    pub fn new(preparation: Preparation, deadline: Instant) -> Self {
        Self {
            preparation,
            deadline,
            prepared: false,
        }
    }

    pub fn poll(&mut self, now: Instant) -> Readiness<Preparation::Error> {
        self.poll_for_activation(now, true)
    }

    /// Readiness can consume a one-shot notification. Retain the prepared
    /// frame while the previous broadcast is being removed from the room.
    pub fn poll_for_activation(
        &mut self,
        now: Instant,
        can_activate: bool,
    ) -> Readiness<Preparation::Error> {
        if !self.prepared {
            match self.preparation.ready() {
                Ok(ready) => self.prepared = ready,
                Err(error) => return Readiness::Failed(error),
            }
        }
        if self.prepared && can_activate {
            Readiness::Ready
        } else if now < self.deadline {
            Readiness::Waiting
        } else {
            Readiness::TimedOut
        }
    }

    pub fn into_preparation(self) -> Preparation {
        self.preparation
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    struct Capture(Result<bool, &'static str>);

    impl CapturePreparation for Capture {
        type Error = &'static str;

        fn ready(&mut self) -> Result<bool, Self::Error> {
            self.0
        }
    }

    #[test]
    fn polling_distinguishes_waiting_timeout_and_preparation_errors() {
        let now = Instant::now();
        let deadline = now + Duration::from_secs(1);
        let mut waiting = PendingShare::new(Capture(Ok(false)), deadline);
        assert!(matches!(waiting.poll(now), Readiness::Waiting));
        assert!(matches!(waiting.poll(deadline), Readiness::TimedOut));
        let mut ready = PendingShare::new(Capture(Ok(true)), deadline);
        assert!(matches!(ready.poll(deadline), Readiness::Ready));
        let mut deferred = PendingShare::new(Capture(Ok(true)), deadline);
        assert!(matches!(
            deferred.poll_for_activation(now, false),
            Readiness::Waiting
        ));
        assert!(matches!(
            deferred.poll_for_activation(deadline, false),
            Readiness::TimedOut
        ));
        let mut failed = PendingShare::new(Capture(Err("worker exited")), deadline);
        assert!(matches!(
            failed.poll(deadline),
            Readiness::Failed("worker exited")
        ));
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EncoderMode {
    #[default]
    Hardware,
    HardwareHevc,
    Automatic,
    Software,
}

impl EncoderMode {
    pub const ALL: [Self; 4] = [
        Self::Automatic,
        Self::Hardware,
        Self::HardwareHevc,
        Self::Software,
    ];
}
