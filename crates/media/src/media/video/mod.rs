pub(super) use crate::media::stream_statistics::StreamStatistics;
pub use campfire_networking::video_wire::EncodedVideoPacket;
#[cfg(all(feature = "test-support", windows))]
pub(super) use campfire_networking::video_wire::is_keyframe;
pub(super) use campfire_networking::video_wire::{MAX_VIDEO_PACKET_BYTES, validate_dimensions};

pub(crate) mod codec;
pub mod encoder_options;
mod picture;
pub(crate) mod player;
pub use picture::Picture;
#[cfg(feature = "test-support")]
pub(crate) mod tests;
pub use codec::DecodedVideoFrame;
pub(crate) use codec::{VideoDecoder, VideoEncoder};
pub use player::{FramePlayout, Player, PlayerWorkers};

/// Decode one requested keyframe in an isolated codec process and return only its thumbnail.
pub fn decode_share_preview(
    packet: bytes::Bytes,
) -> anyhow::Result<campfire_application::capture_catalog::PreviewFrame> {
    use crate::media::codec_process::{Client, Command, Control, Reply};
    use anyhow::{bail, ensure};

    let mut client = Client::start(&Control::default())?;
    let (reply, rgba) = client.call(&Command::DecodePreview, &packet)?;
    let Reply::Preview { width, height } = reply else {
        bail!("Неверный ответ предпросмотра");
    };
    ensure!(
        (1..=640).contains(&width)
            && (1..=360).contains(&height)
            && rgba.len() == width as usize * height as usize * 4,
        "Некорректный размер предпросмотра"
    );
    Ok(campfire_application::capture_catalog::PreviewFrame {
        width,
        height,
        rgba,
    })
}

/// Probe the actual decoder in a disposable process; no capture or playback devices.
pub fn supports_hevc_decode() -> bool {
    use crate::media::codec_process::{Client, Command, Control, Reply};
    let Ok(mut client) = Client::start(&Control::default()) else {
        return false;
    };
    matches!(
        client.call(&Command::ProbeHevc, &[]),
        Ok((Reply::HevcSupport(true), _))
    )
}
