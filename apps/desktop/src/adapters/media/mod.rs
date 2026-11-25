pub(crate) mod audio;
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
#[allow(
    dead_code,
    reason = "The local microphone monitor awaits the Iced settings screen"
)]
pub(crate) mod microphone_check;
pub(crate) mod screen;
pub(crate) mod stream_statistics;
pub(crate) mod video;
pub(crate) mod video_wire;
pub(crate) mod voice_activation;
pub(crate) mod voice_buffer;
pub(crate) mod voice_codec;

pub(crate) mod share_session;
