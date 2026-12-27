//! Screen and audio capture, playback and watched frames for a room session.
use bytes::Bytes;
use campfire_application::{
    capture_catalog::{CaptureCatalog, PreviewFrame, ScreenSource},
    devices::DeviceCatalog,
    playback::FrameSource,
    screen_share::{ScreenAudioSelection, ShareQuality, VideoPacketSink},
};
use campfire_audio::desktop_capture::{self, Capture, PreparedSource};
use campfire_media::EncoderPool;
use campfire_media::{
    screen::{PendingSharing, Sharing, catalog::DesktopCaptureCatalog},
    video::{Player, PlayerWorkers},
};
use campfire_networking::session::RoomConnection;
use campfire_session::platform;
use device_catalog::DesktopDeviceCatalog;
pub use live_video::LiveFrames;
#[cfg(feature = "ui-fixture")]
pub use live_video::ui_fixture::UiFixtureVideo;
use std::sync::Weak;

mod audio_sources;
mod device_catalog;
mod live_video;

#[derive(Default)]
pub struct DesktopMedia {
    pub frames: LiveFrames,
}

impl platform::Media for DesktopMedia {
    fn scan_audio(&self) -> anyhow::Result<platform::AudioScan> {
        Ok(Box::new(DesktopDeviceCatalog.scan_audio()?))
    }

    fn scan_graphics(&self) -> anyhow::Result<platform::GraphicsScan> {
        Ok(Box::new(DesktopDeviceCatalog.scan_graphics()?))
    }

    fn list_sources(&self) -> anyhow::Result<platform::Listing> {
        Ok(Box::new(DesktopCaptureCatalog.list_sources()?))
    }

    fn supports_preview(&self, source: &ScreenSource) -> bool {
        DesktopCaptureCatalog.supports_preview(source)
    }

    fn preview(&self, source: ScreenSource) -> anyhow::Result<platform::Preview> {
        Ok(Box::new(DesktopCaptureCatalog.preview(source)?))
    }

    fn decode_preview(&self, packet: Bytes) -> anyhow::Result<PreviewFrame> {
        campfire_media::video::decode_share_preview(packet)
    }

    fn uses_audio_application_list(&self) -> bool {
        audio_sources::available()
    }

    fn audio_applications(&self) -> Box<dyn platform::AudioApplications> {
        audio_sources::applications()
    }

    fn room_media(&self) -> Box<dyn platform::RoomMedia> {
        Box::new(RoomMedia {
            frames: self.frames.clone(),
            encoders: EncoderPool::default(),
            players: PlayerWorkers::default(),
            hevc_decode: hevc_probe(),
        })
    }

    fn prepare_audio(
        &self,
        choice: ScreenAudioSelection,
        source: &ScreenSource,
        audio_window: Option<&str>,
        connection: &RoomConnection,
    ) -> anyhow::Result<platform::AudioStart> {
        Ok(start_audio(
            desktop_capture::prepare_source(choice, source, audio_window)?,
            connection,
        ))
    }
}

fn start_audio(source: PreparedSource, connection: &RoomConnection) -> platform::AudioStart {
    let (_, audio, pressure) = connection.sharing_output();
    let sender = audio.clone();
    let pressure = pressure.clone();
    Box::new(move || {
        Box::new(Capture::start(source, sender, move || {
            pressure.audio_audience()
        }))
    })
}

struct RoomMedia {
    frames: LiveFrames,
    encoders: EncoderPool,
    players: PlayerWorkers,
    hevc_decode: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl platform::RoomMedia for RoomMedia {
    fn supports_hevc_decode(&self) -> bool {
        self.hevc_decode.load(std::sync::atomic::Ordering::Acquire)
    }
    fn prepare_video(
        &self,
        source: ScreenSource,
        quality: ShareQuality,
        connection: &RoomConnection,
    ) -> platform::VideoPreparation {
        let (sender, _, pressure) = connection.sharing_output();
        platform::VideoPreparation(Box::new(PreparedVideo(self.encoders.prepare(
            source,
            quality,
            sender.clone(),
            pressure.clone(),
        ))))
    }

    fn release_idle_encoders(&self) {
        self.encoders.release_idle();
    }

    fn start_player(&self, peer: &str) -> Box<dyn platform::StreamPlayer> {
        let player = self.frames.start_player(peer, &self.players);
        Box::new(StreamPlayer { player })
    }
    fn remove_frame(&self, peer: &str) {
        self.frames.remove(peer);
    }
}

struct PreparedVideo(PendingSharing);

impl campfire_application::screen_share::CapturePreparation for PreparedVideo {
    type Error = anyhow::Error;

    fn ready(&mut self) -> anyhow::Result<bool> {
        self.0.ready()
    }
}

impl platform::PreparedVideo for PreparedVideo {
    fn activate(self: Box<Self>) -> Box<dyn platform::VideoCapture> {
        Box::new(VideoCapture(self.0.activate()))
    }
}

struct VideoCapture(Sharing);

impl campfire_application::screen_share::CaptureStatus for VideoCapture {
    fn take_capture_error(&self) -> Option<String> {
        self.0.take_capture_error()
    }
}

impl platform::VideoCapture for VideoCapture {
    fn rates(&self) -> campfire_application::media_statistics::SourceRates {
        self.0.statistics().source_rates()
    }
    fn summary(&self) -> campfire_application::media_statistics::VideoSummary {
        self.0.statistics().summary()
    }

    fn encoder_backend(&self) -> Option<campfire_application::diagnostics::EncoderBackend> {
        use campfire_application::diagnostics::EncoderBackend;

        match self.0.statistics().encoder_name().as_deref() {
            Some("mediafoundation") => Some(EncoderBackend::MediaFoundation),
            Some("openh264") => Some(EncoderBackend::OpenH264),
            Some("nvenc") => Some(EncoderBackend::Nvenc),
            Some("vaapi") => Some(EncoderBackend::Vaapi),
            Some("v4l2") => Some(EncoderBackend::V4l2),
            _ => None,
        }
    }
}

struct StreamPlayer {
    player: Player,
}

impl platform::StreamPlayer for StreamPlayer {
    fn sample(&self) -> campfire_application::media_statistics::PlaybackSample {
        self.player.statistics().playback_sample()
    }
    fn input(&self) -> Weak<dyn VideoPacketSink> {
        self.player.input()
    }

    fn take_error(&self) -> Option<campfire_application::playback::DecoderError> {
        self.player.take_error()
    }

    fn summary(&self) -> campfire_application::media_statistics::VideoSummary {
        self.player.statistics().summary()
    }
}

#[cfg(feature = "test-support")]
#[doc(hidden)]
pub mod test_support {
    #[cfg(windows)]
    pub use super::live_video::composition::fixture_cases::*;
    pub use super::live_video::fixture_cases::*;
}

fn hevc_probe() -> std::sync::Arc<std::sync::atomic::AtomicBool> {
    static PROBE: std::sync::OnceLock<std::sync::Arc<std::sync::atomic::AtomicBool>> =
        std::sync::OnceLock::new();
    PROBE
        .get_or_init(|| {
            let supported = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            let result = supported.clone();
            let _ = std::thread::Builder::new()
                .name("campfire-hevc-probe".into())
                .spawn(move || {
                    result.store(
                        campfire_media::video::supports_hevc_decode(),
                        std::sync::atomic::Ordering::Release,
                    );
                });
            supported
        })
        .clone()
}
