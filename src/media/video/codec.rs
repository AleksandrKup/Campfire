use anyhow::{Context, Result, ensure};
use bytes::Bytes;
use moq_video::{Frame, Surface, decode, encode};
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU64, Ordering},
};

use super::encoder_options::EncoderMode;
use super::{EncodedVideoPacket, is_keyframe, validate_dimensions};
pub struct VideoEncoder {
    inner: encode::Encoder,
    session: u64,
    sequence: u64,
    width: u32,
    height: u32,
}
impl VideoEncoder {
    pub fn new(
        width: u32,
        height: u32,
        frames_per_second: u32,
        bits_per_second: u64,
    ) -> Result<Self> {
        Self::with_mode(
            width,
            height,
            frames_per_second,
            bits_per_second,
            EncoderMode::Hardware,
        )
    }

    pub(crate) fn with_mode(
        width: u32,
        height: u32,
        frames_per_second: u32,
        bits_per_second: u64,
        mode: EncoderMode,
    ) -> Result<Self> {
        validate_dimensions(width, height)?;
        ensure!(
            [30, 60].contains(&frames_per_second),
            "Выбери 30 или 60 кадров/с"
        );
        let mut config =
            encode::Config::new(width, height, moq_video::Rate::new(frames_per_second, 1)?);
        config.kind = mode.kind();
        config.bitrate = Some(moq_net::bandwidth::Rate::from_bps(bits_per_second));
        config.gop = encode::Gop::Keyframe {
            interval: frames_per_second / 2,
        };
        let inner = encode::Encoder::new(&config).with_context(|| format!(
            "Не удалось запустить {} ({}×{}, {} кадров/с). Выбери другой кодировщик в настройках трансляции; автоматическое переключение отключено",
            mode.label(), width, height, frames_per_second
        ))?;
        Ok(Self {
            inner,
            session: rand::random(),
            sequence: 0,
            width,
            height,
        })
    }
    pub(crate) fn backend_name(&self) -> &str {
        self.inner.name()
    }
    pub fn encode(&mut self, frame: &Frame) -> Result<Vec<Bytes>> {
        let backend = self.inner.name().to_owned();
        let output = self.inner.encode(frame).with_context(|| {
            format!(
                "Ошибка кодировщика {backend}. Можно выбрать другой режим в настройках трансляции"
            )
        })?;
        self.pack(output)
    }
    pub(crate) fn set_bitrate(&mut self, bits_per_second: u64) -> Result<()> {
        self.inner
            .set_bitrate(moq_net::bandwidth::Rate::from_bps(bits_per_second))?;
        Ok(())
    }
    fn pack(&mut self, frames: Vec<encode::Encoded>) -> Result<Vec<Bytes>> {
        frames
            .into_iter()
            .map(|frame| {
                let packet = EncodedVideoPacket {
                    session: self.session,
                    sequence: self.sequence,
                    timestamp: frame.timestamp.as_micros().try_into()?,
                    width: self.width,
                    height: self.height,
                    keyframe: is_keyframe(&frame.payload),
                    payload: frame.payload,
                };
                self.sequence += 1;
                packet.pack()
            })
            .collect()
    }
    pub fn flush(mut self) -> Result<Vec<Bytes>> {
        let frames = self.inner.flush()?;
        self.pack(frames)
    }
}

pub struct DecodedVideoFrame {
    pub id: u64,
    pub surface: Surface,
    cpu_presentation: Arc<AtomicBool>,
}

impl DecodedVideoFrame {
    pub fn size(&self) -> moq_video::Size {
        moq_video::Size::new(self.surface.width(), self.surface.height())
    }

    pub(crate) fn request_cpu_presentation(&self) {
        self.cpu_presentation.store(true, Ordering::Relaxed);
    }
}

pub struct VideoDecoder {
    inner: Option<decode::Decoder>,
    session: Option<u64>,
    last: Option<u64>,
    waiting_key: bool,
    skipped_packets: u64,
    id: u64,
    cpu_presentation: Arc<AtomicBool>,
}
impl VideoDecoder {
    pub fn new() -> Self {
        Self {
            inner: None,
            session: None,
            last: None,
            waiting_key: true,
            skipped_packets: 0,
            id: 0,
            cpu_presentation: Arc::new(AtomicBool::new(false)),
        }
    }
    pub(super) fn wait_for_keyframe(&mut self) {
        self.waiting_key = true;
    }
    pub(super) fn skipped_packet_count(&self) -> u64 {
        self.skipped_packets
    }
    pub fn decode(&mut self, bytes: Bytes) -> Result<Vec<Arc<DecodedVideoFrame>>> {
        let packet = EncodedVideoPacket::parse(bytes)?;
        if self.session != Some(packet.session)
            || self
                .last
                .is_some_and(|last| last.checked_add(1) != Some(packet.sequence))
        {
            self.waiting_key = true;
        }
        if self.waiting_key {
            if !packet.keyframe {
                self.skipped_packets = self.skipped_packets.saturating_add(1);
                return Ok(vec![]);
            }
            let catalog = moq_mux::codec::h264::config(&packet.payload)?;
            let width = catalog.coded_width.context("В потоке нет ширины")?;
            let height = catalog.coded_height.context("В потоке нет высоты")?;
            validate_dimensions(width, height)?;
            ensure!(
                (width, height) == (packet.width, packet.height),
                "Разрешение потока не совпало с заголовком"
            );
            let mut config = decode::Config::new();
            config.kind = decode::Kind::Hardware;
            self.inner = Some(decode::Decoder::new(&catalog, &config)?);
            self.session = Some(packet.session);
            self.waiting_key = false;
        }
        self.last = Some(packet.sequence);
        let frames = self.inner.as_mut().context("Декодер не запущен")?.decode(
            &packet.payload,
            moq_net::Timestamp::from_micros(packet.timestamp)?,
            packet.keyframe,
        )?;
        frames
            .into_iter()
            .map(|frame| {
                let size = frame.size();
                validate_dimensions(size.width, size.height)?;
                ensure!(
                    (size.width, size.height) == (packet.width, packet.height),
                    "Декодер изменил разрешение"
                );
                static NEXT_ID: AtomicU64 = AtomicU64::new(1);
                self.id += 1;
                let surface = if self.cpu_presentation.load(Ordering::Relaxed) {
                    Surface::I420(frame.surface.into_i420()?)
                } else {
                    frame.surface
                };
                Ok(Arc::new(DecodedVideoFrame {
                    id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
                    surface,
                    cpu_presentation: self.cpu_presentation.clone(),
                }))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn maximum_sequence_does_not_overflow_decoder() {
        let mut decoder = VideoDecoder::new();
        decoder.session = Some(1);
        decoder.last = Some(u64::MAX);
        let packet = EncodedVideoPacket {
            session: 1,
            sequence: 0,
            timestamp: 0,
            width: 1920,
            height: 1080,
            keyframe: false,
            payload: Bytes::from_static(&[0, 0, 1, 0x41]),
        }
        .pack()
        .unwrap();
        assert!(decoder.decode(packet).unwrap().is_empty());
        assert!(decoder.waiting_key);
        assert_eq!(decoder.skipped_packets, 1);
    }
}
