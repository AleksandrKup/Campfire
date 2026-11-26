use super::{
    codec_workers::CodecWorkers,
    desktop_audio::Capture,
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
    pub(crate) fn prepare(
        &self,
        source: Source,
        quality: ShareQuality,
        video_sender: Sender<Bytes>,
        pressure: Arc<VideoSendPressure>,
    ) -> PendingSharing {
        Sharing::prepare(source, video_sender, quality, pressure, &self.0)
    }

    pub(crate) fn release_idle(&self) {
        self.0.release_idle();
    }
}

impl CapturePreparation for PendingSharing {
    type Error = anyhow::Error;

    fn ready(&mut self) -> anyhow::Result<bool> {
        Self::ready(self)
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
