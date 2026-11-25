#[cfg(test)]
#[path = "../../fixtures/audio/mod.rs"]
mod audio;
pub(crate) mod codec_process;
pub(crate) mod codec_workers;
#[cfg(windows)]
#[allow(
    dead_code,
    reason = "Native D3D11 video processing awaits the Iced GPU presenter"
)]
mod d3d11_video;
#[allow(
    dead_code,
    reason = "Screen audio capture is retained until the Iced source controls are wired"
)]
pub(crate) mod desktop_audio;
#[allow(
    dead_code,
    reason = "The device catalog awaits the Iced settings screen"
)]
pub(crate) mod device_catalog;
pub(crate) mod image_preview;
pub(crate) mod screen;
pub(crate) mod stream_statistics;
pub(crate) mod video;
pub(crate) mod video_wire;

pub(crate) mod share_session;
