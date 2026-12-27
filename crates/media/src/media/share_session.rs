use super::{
    codec_workers::CodecWorkers,
    screen::{PendingSharing, ShareQuality, Sharing, Source},
    video::VideoEncoder,
};
use campfire_application::screen_share::{CapturePreparation, CaptureStatus};
use campfire_networking::video_wire::{CapturedVideo, VideoSendPressure};
use std::sync::Arc;
use tokio::sync::mpsc::Sender;

#[derive(Default)]
pub struct EncoderPool(Arc<CodecWorkers<VideoEncoder>>);

impl EncoderPool {
    pub fn prepare(
        &self,
        source: Source,
        quality: ShareQuality,
        video_sender: Sender<CapturedVideo>,
        pressure: Arc<VideoSendPressure>,
    ) -> PendingSharing {
        Sharing::prepare(source, video_sender, quality, pressure, &self.0)
    }

    pub fn release_idle(&self) {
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
        self.errors.try_recv().ok().map(|error| error.detail)
    }
}
