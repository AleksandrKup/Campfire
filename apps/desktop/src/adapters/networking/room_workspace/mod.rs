use crate::{
    global_shortcuts::TalkInput,
    localization::{self, tr},
    media::{
        desktop_audio::{self, Capture, PreparedSource},
        device_catalog::DesktopDeviceCatalog,
        live_video::LiveFrames,
        screen::{PendingSharing, Sharing, catalog::DesktopCaptureCatalog},
        video::{Player, PlayerWorkers},
    },
};
use bytes::Bytes;
use campfire_application::{
    capture_catalog::{CaptureCatalog, PreviewFrame, ScreenSource},
    devices::DeviceCatalog,
    playback::{DecoderFactory, FrameSource},
    profile::preferences::TalkShortcut,
    screen_share::{ScreenAudioSelection, ShareQuality, VideoPacketSink},
};
use campfire_media::EncoderPool;
use campfire_networking::session::RoomConnection;
use campfire_session::{platform, room_workspace::Platform};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Weak},
    time::Instant,
};

mod audio_sources;

#[derive(Default)]
pub(crate) struct DesktopMedia {
    pub(crate) frames: LiveFrames,
}

pub(crate) fn platform(media: Arc<DesktopMedia>) -> Platform {
    Platform {
        media,
        ui: Arc::new(Ui),
    }
}

struct Ui;

impl platform::DesktopUi for Ui {
    fn talk_input(&self) -> Box<dyn platform::TalkInput> {
        Box::new(TalkInput::default())
    }

    fn select_language(&self, code: &str) {
        localization::select(code);
    }

    fn pick_attachments(&self) -> Vec<PathBuf> {
        rfd::FileDialog::new()
            .set_title(tr!(choose_files_to_attach))
            .pick_files()
            .unwrap_or_default()
    }

    fn pick_avatar(&self) -> Option<PathBuf> {
        rfd::FileDialog::new()
            .set_title(tr!(choose_a_campfire_avatar))
            .add_filter(tr!(png_and_jpeg_images), &["png", "jpg", "jpeg"])
            .pick_file()
    }

    fn pick_backup(&self, directory: &Path) -> Option<PathBuf> {
        rfd::FileDialog::new()
            .set_title(tr!(campfire_backup))
            .set_directory(directory)
            .add_filter(tr!(campfire_backup_2), &["age"])
            .pick_file()
    }

    fn chat_media_caption(
        &self,
        text: &str,
        kind: campfire_application::chat::MediaKind,
        name: &str,
    ) -> Option<String> {
        localization::chat_media_caption(text, kind, name)
    }

    fn files_caption(&self, count: usize) -> String {
        tr!(files_3, count)
    }

    fn image_caption(&self) -> String {
        tr!(image_sent).into()
    }

    fn incoming_call_caption(&self, name: &str) -> String {
        tr!(incoming_call_3, name = name)
    }
}

impl platform::Media for DesktopMedia {
    fn scan_audio(&self) -> anyhow::Result<platform::AudioScan> {
        Ok(Box::new(DesktopDeviceCatalog.scan_audio()?))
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
        crate::media::video::decode_share_preview(packet)
    }

    fn uses_audio_application_list(&self) -> bool {
        audio_sources::available()
    }

    fn audio_applications(&self) -> Box<dyn platform::AudioApplications> {
        Box::new(audio_sources::Applications::default())
    }

    fn room_media(&self) -> Box<dyn platform::RoomMedia> {
        Box::new(RoomMedia {
            frames: self.frames.clone(),
            encoders: EncoderPool::default(),
            players: PlayerWorkers::default(),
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
            desktop_audio::resolve_source(choice, source, audio_window)?.prepare()?,
            connection,
        ))
    }
}

impl platform::TalkInput for TalkInput {
    fn pressed(&mut self, shortcut: TalkShortcut) -> bool {
        Self::pressed(self, shortcut)
    }
    fn release(&mut self) {
        Self::release(self);
    }
}

fn start_audio(source: PreparedSource, connection: &RoomConnection) -> platform::AudioStart {
    let sender = connection.sharing_output().1.clone();
    Box::new(move || Box::new(Capture::start(source, sender)))
}

struct RoomMedia {
    frames: LiveFrames,
    encoders: EncoderPool,
    players: PlayerWorkers,
}

impl platform::RoomMedia for RoomMedia {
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

    fn start_player(&self) -> Box<dyn platform::StreamPlayer> {
        Box::new(StreamPlayer {
            player: self.players.start_decoder(|_| {}),
            frames: self.frames.clone(),
        })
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
    fn summary(&self) -> campfire_application::media_statistics::VideoSummary {
        self.0.statistics().summary()
    }
}

struct StreamPlayer {
    player: Player,
    frames: LiveFrames,
}

impl platform::StreamPlayer for StreamPlayer {
    fn input(&self) -> Weak<dyn VideoPacketSink> {
        self.player.input()
    }

    fn present_due(&self, peer: &str, now: Instant) {
        if let (Some(frame), _) = self.player.take_due(now) {
            self.frames.publish(peer, frame);
        }
    }

    fn take_error(&self) -> Option<String> {
        self.player.take_error()
    }

    fn summary(&self) -> campfire_application::media_statistics::VideoSummary {
        self.player.statistics().summary()
    }
}
