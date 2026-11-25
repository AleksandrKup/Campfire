pub use crate::media::stream_statistics::StreamStatistics;
pub use campfire_networking::video_wire::{
    EncodedVideoPacket, MAX_VIDEO_PACKET_BYTES, is_keyframe, validate_dimensions,
};

mod codec;
pub(crate) mod encoder_options;
mod picture;
mod player;
pub(crate) use picture::Picture;
#[cfg(test)]
mod tests;
pub use codec::{DecodedVideoFrame, VideoDecoder, VideoEncoder};
pub(crate) use player::{Player, PlayerWorkers};

/// Decode one requested keyframe in an isolated codec process and return only its thumbnail.
pub(crate) fn decode_share_preview(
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
