use super::super::video::MAX_VIDEO_PACKET_BYTES;
use anyhow::{Context, Result, ensure};
use serde::{Serialize, de::DeserializeOwned};
use std::io::{Read, Write};

pub(super) fn send<T: Serialize>(output: &mut impl Write, header: &T, data: &[u8]) -> Result<()> {
    let header = serde_json::to_vec(header)?;
    ensure!(
        header.len() <= 8192 && data.len() <= MAX_VIDEO_PACKET_BYTES,
        "Слишком большое сообщение кодека"
    );
    output.write_all(&(header.len() as u32).to_le_bytes())?;
    output.write_all(&(data.len() as u32).to_le_bytes())?;
    output.write_all(&header)?;
    output.write_all(data)?;
    output.flush()?;
    Ok(())
}

pub(super) fn receive<T: DeserializeOwned>(input: &mut impl Read) -> Result<(T, Vec<u8>)> {
    receive_next(input)?.ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::UnexpectedEof,
            "Процесс кодека закрыл канал",
        )
        .into()
    })
}

pub(super) fn receive_next<T: DeserializeOwned>(
    input: &mut impl Read,
) -> Result<Option<(T, Vec<u8>)>> {
    let mut prefix = [0; 8];
    if input.read(&mut prefix[..1])? == 0 {
        return Ok(None);
    }
    input
        .read_exact(&mut prefix[1..])
        .context("Процесс кодека закрыл канал")?;
    let header_len = u32::from_le_bytes(prefix[..4].try_into()?) as usize;
    let data_len = u32::from_le_bytes(prefix[4..].try_into()?) as usize;
    ensure!(
        (1..=8192).contains(&header_len) && data_len <= MAX_VIDEO_PACKET_BYTES,
        "Недопустимая длина сообщения кодека"
    );
    let mut header = vec![0; header_len];
    input.read_exact(&mut header)?;
    let header = serde_json::from_slice(&header)?;
    let mut data = vec![0; data_len];
    input.read_exact(&mut data)?;
    Ok(Some((header, data)))
}

#[cfg(feature = "test-support")]
pub(crate) mod tests {
    use super::*;
    pub fn bounded_messages_preserve_binary_frames_and_check_lengths_before_reading() {
        let eof = receive::<u8>(&mut &[][..]).unwrap_err();
        assert!(super::super::super::video::player::needs_software_fallback(
            Some(campfire_application::playback::StreamCodec::H264),
            &eof
        ));
        let mut message = Vec::new();
        send(&mut message, &7u8, &[0, 10, 13, 255]).unwrap();
        assert_eq!(
            receive::<u8>(&mut &message[..]).unwrap(),
            (7, vec![0, 10, 13, 255])
        );
        assert!(receive::<u8>(&mut &message[..message.len() - 1]).is_err());
        message[4..8].copy_from_slice(&((MAX_VIDEO_PACKET_BYTES + 1) as u32).to_le_bytes());
        assert!(receive::<u8>(&mut &message[..8]).is_err());
    }
}
