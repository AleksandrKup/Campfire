pub(crate) mod audio;
pub(crate) mod codec_process;
pub(crate) mod codec_workers;
#[cfg(all(test, windows))]
mod d3d11_video;
#[allow(
    dead_code,
    reason = "Screen audio capture is retained until the Iced source controls are wired"
)]
pub(crate) mod desktop_audio;
#[cfg(test)]
pub(crate) mod device_catalog;
pub(crate) mod image_preview;
#[cfg(test)]
pub(crate) mod microphone_check;
pub(crate) mod screen;
pub(crate) mod stream_statistics;
pub(crate) mod video;
// The native renderer remains available to its regression fixtures.
#[cfg(test)]
pub(crate) mod video_gl;
pub(crate) mod video_wire;
pub(crate) mod voice_activation;
pub(crate) mod voice_buffer;
pub(crate) mod voice_codec;

pub(crate) mod share_session;
