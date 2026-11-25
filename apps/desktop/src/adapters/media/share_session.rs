use super::{
    codec_workers::CodecWorkers,
    desktop_audio::{Capture, PreparedSource},
    screen::{PendingSharing, ShareQuality, Sharing, Source},
    video::VideoEncoder,
};
use bytes::Bytes;
use campfire_application::screen_share::{CapturePreparation, CaptureStatus};
use campfire_networking::video_wire::VideoSendPressure;
use std::sync::Arc;
use tokio::sync::mpsc::Sender;

#[derive(Default)]
pub(crate) struct EncoderPool(Arc<CodecWorkers<VideoEncoder>>);

impl EncoderPool {
    #[allow(
        dead_code,
        reason = "Iced has not connected the screen sharing controls"
    )]
    pub(crate) fn release_idle(&self) {
        self.0.release_idle();
    }
}

pub(crate) struct ShareRequest<'a> {
    pub(crate) source: Source,
    pub(crate) quality: ShareQuality,
    pub(crate) audio: Option<PreparedSource>,
    pub(crate) encoders: &'a EncoderPool,
}

pub(crate) struct PreparedShare {
    video: PendingSharing,
    audio: Option<PreparedAudio>,
}

impl PreparedShare {
    pub(crate) fn start(
        request: ShareRequest<'_>,
        video_sender: Sender<Bytes>,
        audio_sender: &Sender<Bytes>,
        pressure: Arc<VideoSendPressure>,
    ) -> Self {
        Self {
            video: Sharing::prepare(
                request.source,
                video_sender,
                request.quality,
                pressure,
                &request.encoders.0,
            ),
            audio: request
                .audio
                .map(|source| PreparedAudio(source, audio_sender.clone())),
        }
    }

    #[allow(
        dead_code,
        reason = "Iced has not connected the screen sharing controls"
    )]
    pub(crate) fn activate(self) -> (Sharing, Option<PreparedAudio>) {
        (self.video.activate(), self.audio)
    }
}

impl CapturePreparation for PreparedShare {
    type Error = anyhow::Error;

    fn ready(&mut self) -> anyhow::Result<bool> {
        self.video.ready()
    }
}

pub(crate) struct PreparedAudio(PreparedSource, Sender<Bytes>);

impl PreparedAudio {
    #[allow(
        dead_code,
        reason = "Iced has not connected the screen sharing controls"
    )]
    pub(crate) fn start(self) -> Capture {
        Capture::start(self.0, self.1)
    }
}

impl CaptureStatus for Sharing {
    fn take_capture_error(&self) -> Option<String> {
        self.errors.try_recv().ok()
    }
}

impl CaptureStatus for Capture {
    fn take_capture_error(&self) -> Option<String> {
        self.errors.try_recv().ok()
    }
}
