use crate::media::codec_workers::IdleCodec;
use anyhow::{Context, Result, ensure};
use bytes::Bytes;
use moq_video::{Frame, Surface, decode, encode};
use sha2::{Digest, Sha256};
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU64, Ordering},
};
#[cfg(windows)]
use windows::Win32::Graphics::Direct3D11::ID3D11Device;

use super::encoder_options::{EncoderMode, encoder_kind, encoder_label};
#[cfg(all(feature = "test-support", windows))]
use super::is_keyframe;
use super::{EncodedVideoPacket, validate_dimensions};
use campfire_networking::video_wire::VideoCodec;

mod first_picture;
mod parameters;
use parameters::PacketParameters;

/// An error after a native backend was selected, not a rejected network packet.
#[derive(Debug)]
pub(crate) struct DecoderBackendFailure(pub(crate) anyhow::Error);
impl std::fmt::Display for DecoderBackendFailure {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}", self.0)
    }
}
impl std::error::Error for DecoderBackendFailure {}

enum EncoderInput {
    SystemMemory,
    #[cfg(windows)]
    Direct3D(ID3D11Device),
    #[cfg(target_os = "linux")]
    DmaBuf,
}

impl EncoderInput {
    fn from_surface(surface: &Surface) -> Result<Self> {
        Ok(match surface {
            Surface::I420(_) => Self::SystemMemory,
            #[cfg(windows)]
            Surface::Texture(texture) => Self::Direct3D(texture.device().clone()),
            #[cfg(target_os = "linux")]
            Surface::DmaBuf(_) => Self::DmaBuf,
            _ => anyhow::bail!("Неподдерживаемый тип кадра для кодирования"),
        })
    }

    fn matches(&self, surface: &Surface) -> bool {
        match (self, surface) {
            (Self::SystemMemory, Surface::I420(_)) => true,
            #[cfg(windows)]
            (Self::Direct3D(device), Surface::Texture(texture)) => device == texture.device(),
            #[cfg(target_os = "linux")]
            (Self::DmaBuf, Surface::DmaBuf(_)) => true,
            _ => false,
        }
    }
}

pub struct VideoEncoder {
    inner: encode::Encoder,
    mode: EncoderMode,
    session: u64,
    sequence: u64,
    width: u32,
    height: u32,
    frames_per_second: u32,
    bits_per_second: u64,
    input: Option<EncoderInput>,
}
impl VideoEncoder {
    #[cfg(feature = "test-support")]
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
        config.kind = encoder_kind(mode);
        config.codec = if mode == EncoderMode::HardwareHevc {
            encode::Codec::H265
        } else {
            encode::Codec::H264
        };
        config.bitrate = Some(moq_net::bandwidth::Rate::from_bps(bits_per_second));
        config.gop = encode::Gop::Keyframe {
            interval: frames_per_second / 2,
        };
        let inner = encode::Encoder::new(&config).with_context(|| format!(
            "Не удалось запустить {} ({}×{}, {} кадров/с). Выбери другой кодировщик в настройках трансляции; автоматическое переключение отключено",
            encoder_label(mode), width, height, frames_per_second
        ))?;
        Ok(Self {
            inner,
            mode,
            session: rand::random(),
            sequence: 0,
            width,
            height,
            frames_per_second,
            bits_per_second,
            input: None,
        })
    }
    pub(crate) fn for_sharing(
        first_frame: &Frame,
        frames_per_second: u32,
        bits_per_second: u64,
        mode: EncoderMode,
        idle: &mut IdleCodec<Self>,
    ) -> Result<Self> {
        let size = first_frame.size();
        if let Some(mut cached) = idle.take()
            && mode != EncoderMode::Software
            && cached.mode == mode
            && cached.is_reusable()
            && (cached.width, cached.height, cached.frames_per_second)
                == (size.width, size.height, frames_per_second)
            && cached.matches_input(first_frame)
            && (cached.bits_per_second == bits_per_second
                || cached.set_bitrate(bits_per_second).is_ok())
            && cached.inner.cut().is_ok()
        {
            cached.session = cached.session.wrapping_add(1);
            cached.sequence = 0;
            return Ok(cached);
        }
        let mut encoder = Self::with_mode(
            size.width,
            size.height,
            frames_per_second,
            bits_per_second,
            mode,
        )?;
        encoder.input = Some(EncoderInput::from_surface(&first_frame.surface)?);
        Ok(encoder)
    }

    pub(crate) fn matches_mode(&self, mode: EncoderMode) -> bool {
        self.mode == mode
    }

    pub(crate) fn matches_input(&self, frame: &Frame) -> bool {
        self.input
            .as_ref()
            .is_some_and(|input| input.matches(&frame.surface))
    }
    pub(crate) fn backend_name(&self) -> &str {
        self.inner.name()
    }
    pub(crate) fn request_keyframe(&mut self) {
        // Some drivers can only emit IDRs at their configured GOP boundary.
        let _ = self.inner.cut();
    }
    pub fn encode(&mut self, frame: &Frame) -> Result<Vec<Bytes>> {
        let output = self.inner.encode(frame).with_context(|| {
            let backend = self.inner.name();
            format!(
                "Ошибка кодировщика {backend}. Можно выбрать другой режим в настройках трансляции"
            )
        })?;
        self.pack(output)
    }
    pub(crate) fn encode_for_share(
        &mut self,
        frame: &Frame,
        flush_if_buffered: bool,
    ) -> Result<Vec<Bytes>> {
        let packets = self.encode(frame)?;
        if !packets.is_empty() || !flush_if_buffered {
            return Ok(packets);
        }
        // A hardware encoder can buffer the only input on a static screen.
        // Drain once at start/recovery, never once per ordinary predicted frame.
        let packets = self.drain_packets()?;
        self.request_keyframe();
        Ok(packets)
    }

    pub(crate) fn set_bitrate(&mut self, bits_per_second: u64) -> Result<()> {
        self.inner
            .set_bitrate(moq_net::bandwidth::Rate::from_bps(bits_per_second))?;
        self.bits_per_second = bits_per_second;
        Ok(())
    }
    fn pack(&mut self, frames: Vec<encode::Encoded>) -> Result<Vec<Bytes>> {
        frames
            .into_iter()
            .map(|frame| {
                let packet = EncodedVideoPacket {
                    codec: if self.mode == EncoderMode::HardwareHevc {
                        VideoCodec::H265
                    } else {
                        VideoCodec::H264
                    },
                    session: self.session,
                    sequence: self.sequence,
                    timestamp: frame.timestamp.as_micros().try_into()?,
                    width: self.width,
                    height: self.height,
                    keyframe: if self.mode == EncoderMode::HardwareHevc {
                        VideoCodec::H265
                    } else {
                        VideoCodec::H264
                    }
                    .is_keyframe(&frame.payload),
                    payload: frame.payload,
                };
                self.sequence += 1;
                packet.pack()
            })
            .collect()
    }
    pub(crate) fn drain_packets(&mut self) -> Result<Vec<Bytes>> {
        let frames = self.inner.flush()?;
        self.pack(frames)
    }

    #[cfg(feature = "test-support")]
    pub fn flush(mut self) -> Result<Vec<Bytes>> {
        self.drain_packets()
    }

    /// On a planned stop, let an asynchronous MFT finish outstanding GPU
    /// work on its owner thread. The retiring audience must not see the
    /// tail. A driver error falls back to the backend's cancellation path.
    pub(crate) fn retire(self) {
        if self.is_reusable() {
            let _ = self.inner.finish();
        }
    }

    pub(crate) fn is_reusable(&self) -> bool {
        self.backend_name() == "mediafoundation"
    }
}

pub struct DecodedVideoFrame {
    pub(in crate::media) id: u64,
    pub(in crate::media) session: u64,
    pub(in crate::media) timestamp_us: u64,
    pub(in crate::media) surface: super::Picture,
    cpu_presentation: Arc<AtomicBool>,
}

impl DecodedVideoFrame {
    pub fn surface(&self) -> &super::Picture {
        &self.surface
    }

    pub fn frame_id(&self) -> u64 {
        self.id
    }

    pub(crate) fn picture(
        surface: super::Picture,
        cpu_presentation: Arc<AtomicBool>,
        session: u64,
        timestamp_us: u64,
    ) -> Arc<Self> {
        static NEXT_ID: AtomicU64 = AtomicU64::new(1);
        Arc::new(Self {
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            session,
            timestamp_us,
            surface,
            cpu_presentation,
        })
    }
    #[cfg(any(feature = "test-support", windows))]
    pub fn size(&self) -> moq_video::Size {
        moq_video::Size::new(self.surface.width(), self.surface.height())
    }

    #[allow(
        dead_code,
        reason = "Only Windows uses native textures and can request CPU fallback"
    )]
    pub fn request_cpu_presentation(&self) -> bool {
        !self.cpu_presentation.swap(true, Ordering::Relaxed)
    }
}

pub(crate) struct ReusableDecoder {
    inner: decode::Decoder,
    parameter_sets: Option<[u8; 32]>,
    codec: VideoCodec,
    drained: bool,
}

impl ReusableDecoder {
    fn reuse_for(mut self, parameter_sets: Option<[u8; 32]>, codec: VideoCodec) -> Option<Self> {
        if self.codec != codec || self.parameter_sets != parameter_sets || !self.can_reuse() {
            return None;
        }
        if !self.drained {
            self.inner.flush().ok()?;
        }
        self.drained = false;
        Some(self)
    }

    fn can_reuse(&self) -> bool {
        self.parameter_sets.is_some() && self.inner.name() == "mediafoundation"
    }
}

#[cfg(all(feature = "test-support", windows))]
fn h264_parameter_sets(payload: &Bytes) -> Option<[u8; 32]> {
    parameter_sets(payload, VideoCodec::H264)
}

fn parameter_sets(payload: &Bytes, codec: VideoCodec) -> Option<[u8; 32]> {
    use moq_mux::codec::annexb::NalIterator;

    let mut payload = payload.clone();
    let mut units = NalIterator::new(&mut payload);
    let mut has_vps = codec == VideoCodec::H264;
    let mut has_sps = false;
    let mut has_pps = false;
    let mut digest = Sha256::new();
    digest.update([match codec {
        VideoCodec::H264 => 0,
        VideoCodec::H265 => 1,
    }]);
    let mut add_unit = |unit: Bytes| {
        match unit.first().map(|byte| match codec {
            VideoCodec::H264 => byte & 31,
            VideoCodec::H265 => (byte >> 1) & 63,
        }) {
            Some(32) if codec == VideoCodec::H265 => has_vps = true,
            Some(7) if codec == VideoCodec::H264 => has_sps = true,
            Some(33) if codec == VideoCodec::H265 => has_sps = true,
            Some(8) if codec == VideoCodec::H264 => has_pps = true,
            Some(34) if codec == VideoCodec::H265 => has_pps = true,
            _ => return,
        }
        digest.update((unit.len() as u64).to_le_bytes());
        digest.update(&unit);
    };
    for unit in units.by_ref() {
        add_unit(unit.ok()?);
    }
    if let Some(last) = units.flush().ok()? {
        add_unit(last);
    }
    (has_vps && has_sps && has_pps).then(|| digest.finalize().into())
}

pub struct VideoDecoder {
    inner: Option<ReusableDecoder>,
    session: Option<u64>,
    last: Option<u64>,
    waiting_key: bool,
    first_picture: first_picture::FirstPicture,
    skipped_packets: u64,
    id: u64,
    cpu_presentation: Arc<AtomicBool>,
    parameters: PacketParameters,
    software_h264: bool,
}
impl VideoDecoder {
    pub fn new() -> Self {
        Self {
            inner: None,
            session: None,
            last: None,
            waiting_key: true,
            first_picture: first_picture::FirstPicture::default(),
            skipped_packets: 0,
            id: 0,
            cpu_presentation: Arc::new(AtomicBool::new(false)),
            parameters: PacketParameters::default(),
            software_h264: false,
        }
    }
    pub(crate) fn prefer_software_h264(&mut self, software: bool) {
        if software && !self.software_h264 {
            self.software_h264 = true;
            if self
                .inner
                .as_ref()
                .is_some_and(|codec| codec.codec == VideoCodec::H264)
            {
                self.inner = None;
                self.waiting_key = true;
            }
        }
    }
    pub(crate) fn wait_for_keyframe(&mut self) {
        self.waiting_key = true;
    }
    pub(crate) fn skipped_packet_count(&self) -> u64 {
        self.skipped_packets
    }
    #[cfg(all(feature = "test-support", windows))]
    pub(super) fn park(&mut self, idle: &mut IdleCodec<ReusableDecoder>) {
        if let Some(mut codec) = self.inner.take()
            && codec.can_reuse()
            && codec.inner.flush().is_ok()
        {
            codec.drained = true;
            idle.store(codec);
        }
    }

    #[cfg(feature = "test-support")]
    pub fn decode(&mut self, bytes: Bytes) -> Result<Vec<Arc<DecodedVideoFrame>>> {
        self.decode_packet(bytes, None)
    }

    pub(crate) fn decode_packet(
        &mut self,
        bytes: Bytes,
        idle: Option<&mut IdleCodec<ReusableDecoder>>,
    ) -> Result<Vec<Arc<DecodedVideoFrame>>> {
        let packet = EncodedVideoPacket::parse(bytes)?;
        let frames = self.decode_frames(&packet, idle, false)?;
        frames
            .into_iter()
            .map(|frame| {
                self.id += 1;
                let surface = if self.cpu_presentation.load(Ordering::Relaxed) {
                    Surface::I420(frame.surface.into_i420()?)
                } else {
                    frame.surface
                };
                Ok(DecodedVideoFrame::picture(
                    super::Picture::Local(surface),
                    self.cpu_presentation.clone(),
                    packet.session,
                    frame.timestamp.as_micros().try_into()?,
                ))
            })
            .collect()
    }

    /// Drain a one-shot decode when the codec delays the first frame.
    pub(in crate::media) fn preview_frame(&mut self, bytes: Bytes) -> Result<Frame> {
        let packet = EncodedVideoPacket::parse(bytes)?;
        ensure!(packet.keyframe, "Для предпросмотра нужен ключевой кадр");
        self.decode_frames(&packet, None, true)?
            .pop()
            .context("Ключевой кадр не содержит изображения")
    }

    fn decode_frames(
        &mut self,
        packet: &EncodedVideoPacket,
        idle: Option<&mut IdleCodec<ReusableDecoder>>,
        drain: bool,
    ) -> Result<Vec<Frame>> {
        let parameters = PacketParameters::inspect(packet)?;
        if self
            .inner
            .as_ref()
            .is_some_and(|decoder| decoder.codec != packet.codec)
            || self.session != Some(packet.session)
            || self
                .last
                .is_some_and(|last| last.checked_add(1) != Some(packet.sequence))
        {
            self.waiting_key = true;
        }
        if !self.waiting_key && parameters.changes(&self.parameters) {
            ensure!(
                packet.keyframe,
                "Параметры видеопотока изменились без ключевого кадра"
            );
            self.waiting_key = true;
        }
        let opening = self.waiting_key;
        if opening {
            if !packet.keyframe {
                self.skipped_packets = self.skipped_packets.saturating_add(1);
                return Ok(vec![]);
            }
            parameters.require_complete()?;
            let catalog = match packet.codec {
                VideoCodec::H264 => moq_mux::codec::h264::config(&packet.payload)?,
                VideoCodec::H265 => moq_mux::codec::h265::config(&packet.payload)?,
            };
            let width = catalog.coded_width.context("В потоке нет ширины")?;
            let height = catalog.coded_height.context("В потоке нет высоты")?;
            validate_dimensions(width, height)?;
            ensure!(
                (width, height) == (packet.width, packet.height),
                "Разрешение потока не совпало с заголовком"
            );
            let parameter_sets = parameter_sets(&packet.payload, packet.codec);
            let cached = self
                .inner
                .take()
                .or_else(|| idle.and_then(IdleCodec::take))
                .filter(|codec| {
                    !self.software_h264
                        || packet.codec != VideoCodec::H264
                        || codec.inner.name() == "openh264"
                })
                .and_then(|codec| codec.reuse_for(parameter_sets, packet.codec));
            self.inner = Some(match cached {
                Some(codec) => codec,
                None => {
                    let mut config = decode::Config::new();
                    if packet.codec == VideoCodec::H265 {
                        config.coded_size = Some(moq_video::Size::new(width, height));
                    }
                    config.kind = if self.software_h264 && packet.codec == VideoCodec::H264 {
                        decode::Kind::Software
                    } else {
                        decode::Kind::Auto
                    };
                    #[cfg(target_os = "linux")]
                    {
                        config.output = moq_video::Output::Cpu;
                    }
                    ReusableDecoder {
                        inner: decode::Decoder::new(&catalog, &config)
                            .map_err(|error| DecoderBackendFailure(error.into()))?,
                        parameter_sets,
                        codec: packet.codec,
                        drained: false,
                    }
                }
            });
            self.session = Some(packet.session);
            self.waiting_key = false;
            self.parameters = parameters;
        } else if packet.keyframe
            && let Some(codec) = &mut self.inner
        {
            codec.parameter_sets = parameter_sets(&packet.payload, packet.codec);
        }
        self.last = Some(packet.sequence);
        let decoder = &mut self.inner.as_mut().context("Декодер не запущен")?.inner;
        let hardware = decoder.name() != "openh264";
        let timestamp = moq_net::Timestamp::from_micros(packet.timestamp)?;
        let mut run = |step| {
            match step {
                first_picture::Step::Submit => {
                    decoder.decode(&packet.payload, timestamp, packet.keyframe)
                }
                first_picture::Step::Drain => decoder.flush(),
            }
            .map_err(|error| {
                if hardware {
                    anyhow::Error::new(DecoderBackendFailure(error.into()))
                } else {
                    error.into()
                }
            })
        };
        let frames = if hardware && !drain {
            self.first_picture.decode(opening, run)?
        } else {
            let frames = run(first_picture::Step::Submit)?;
            if drain && frames.is_empty() {
                run(first_picture::Step::Drain)?
            } else {
                frames
            }
        };
        for frame in &frames {
            let size = frame.size();
            validate_dimensions(size.width, size.height)?;
            ensure!(
                (size.width, size.height) == (packet.width, packet.height),
                "Декодер изменил разрешение"
            );
        }
        Ok(frames)
    }
}

#[cfg(all(feature = "test-support", windows))]
pub(crate) mod tests;

#[cfg(feature = "test-support")]
pub(crate) mod stability_tests;
