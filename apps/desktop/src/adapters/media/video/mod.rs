pub use crate::media::stream_statistics::StreamStatistics;
use anyhow::{Result, ensure};
use bytes::{BufMut, Bytes, BytesMut};

mod codec;
pub(crate) mod encoder_options;
mod picture;
#[allow(
    dead_code,
    reason = "Retain the frame decoder, queue and playout for the Iced video renderer"
)]
mod player;
pub(crate) use picture::Picture;
#[cfg(test)]
mod tests;
pub use codec::{DecodedVideoFrame, VideoDecoder, VideoEncoder};
#[cfg(test)]
pub use player::Player;
pub(crate) use player::PlayerInput;
#[cfg(test)]
pub(crate) use player::PlayerWorkers;
#[cfg(all(test, windows))]
pub(crate) use tests::joined_video_room;
pub const MAX_VIDEO_PACKET_BYTES: usize = 16 * 1024 * 1024;
const VIDEO_HEADER_BYTES: usize = 45;
const KEYFRAME_OFFSET: usize = 36;
pub const MAX_PIXELS: u64 = 4096 * 2160;

pub fn validate_dimensions(width: u32, height: u32) -> Result<()> {
    ensure!(
        width > 0
            && height > 0
            && width <= 8192
            && height <= 8192
            && u64::from(width) * u64::from(height) <= MAX_PIXELS,
        "Разрешение выше поддерживаемого 4K"
    );
    ensure!(
        width.is_multiple_of(2) && height.is_multiple_of(2),
        "Для трансляции выбери окно с чётной шириной и высотой"
    );
    Ok(())
}

#[derive(Clone)]
pub struct EncodedVideoPacket {
    pub session: u64,
    pub sequence: u64,
    pub timestamp: u64,
    pub width: u32,
    pub height: u32,
    pub keyframe: bool,
    pub payload: Bytes,
}
impl EncodedVideoPacket {
    fn is_queue_keyframe(bytes: &Bytes) -> bool {
        // Only an actual IDR may displace the frames already in the queue.
        // Avoid scanning the full H.264 payload for every dependent frame.
        bytes.get(KEYFRAME_OFFSET) == Some(&1) && Self::parse(bytes.clone()).is_ok()
    }

    pub fn pack(&self) -> Result<Bytes> {
        validate_dimensions(self.width, self.height)?;
        ensure!(
            self.payload.len() + VIDEO_HEADER_BYTES <= MAX_VIDEO_PACKET_BYTES,
            "Слишком большой видеопакет"
        );
        let mut bytes = BytesMut::with_capacity(VIDEO_HEADER_BYTES + self.payload.len());
        bytes.extend_from_slice(b"CFV2");
        bytes.put_u64(self.session);
        bytes.put_u64(self.sequence);
        bytes.put_u64(self.timestamp);
        bytes.put_u32(self.width);
        bytes.put_u32(self.height);
        bytes.put_u8(u8::from(self.keyframe));
        bytes.put_u64(0); // Reserved, must be zero in this wire version.
        bytes.extend_from_slice(&self.payload);
        Ok(bytes.freeze())
    }
    pub fn parse(bytes: Bytes) -> Result<Self> {
        ensure!(
            bytes.len() >= VIDEO_HEADER_BYTES
                && bytes.len() <= MAX_VIDEO_PACKET_BYTES
                && &bytes[..4] == b"CFV2",
            "Неизвестный формат трансляции"
        );
        ensure!(
            bytes[KEYFRAME_OFFSET] <= 1 && bytes[KEYFRAME_OFFSET + 1..45] == [0; 8],
            "Неверный заголовок трансляции"
        );
        let packet = Self {
            session: u64::from_be_bytes(bytes[4..12].try_into()?),
            sequence: u64::from_be_bytes(bytes[12..20].try_into()?),
            timestamp: u64::from_be_bytes(bytes[20..28].try_into()?),
            width: u32::from_be_bytes(bytes[28..32].try_into()?),
            height: u32::from_be_bytes(bytes[32..36].try_into()?),
            keyframe: bytes[KEYFRAME_OFFSET] != 0,
            payload: bytes.slice(VIDEO_HEADER_BYTES..),
        };
        validate_dimensions(packet.width, packet.height)?;
        ensure!(
            packet.keyframe == is_keyframe(&packet.payload),
            "Неверный тип видеокадра"
        );
        Ok(packet)
    }
}

pub fn is_keyframe(bytes: &[u8]) -> bool {
    bytes
        .windows(4)
        .any(|byte_window| byte_window[..3] == [0, 0, 1] && byte_window[3] & 31 == 5)
}
