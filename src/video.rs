pub use crate::stream_statistics::StreamStatistics;
use anyhow::{Context, Result, ensure};
use bytes::{BufMut, Bytes, BytesMut};
use moq_video::{Frame, I420, decode, encode};
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

pub const MAX_VIDEO_PACKET_BYTES: usize = 16 * 1024 * 1024;
const VIDEO_HEADER_BYTES: usize = 45;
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
            bytes[36] <= 1 && bytes[37..45] == [0; 8],
            "Неверный заголовок трансляции"
        );
        let packet = Self {
            session: u64::from_be_bytes(bytes[4..12].try_into()?),
            sequence: u64::from_be_bytes(bytes[12..20].try_into()?),
            timestamp: u64::from_be_bytes(bytes[20..28].try_into()?),
            width: u32::from_be_bytes(bytes[28..32].try_into()?),
            height: u32::from_be_bytes(bytes[32..36].try_into()?),
            keyframe: bytes[36] != 0,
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
        megabits_per_second: u32,
    ) -> Result<Self> {
        validate_dimensions(width, height)?;
        ensure!(
            [30, 60].contains(&frames_per_second),
            "Выбери 30 или 60 кадров/с"
        );
        let mut config =
            encode::Config::new(width, height, moq_video::Rate::new(frames_per_second, 1)?);
        config.kind = encode::Kind::Hardware;
        config.bitrate = Some(moq_net::bandwidth::Rate::from_bps(
            u64::from(megabits_per_second) * 1_000_000,
        ));
        config.gop = encode::Gop::Keyframe {
            interval: frames_per_second / 2,
        };
        let inner = encode::Encoder::new(&config).context("Аппаратный видеокодер недоступен")?;
        Ok(Self {
            inner,
            session: rand::random(),
            sequence: 0,
            width,
            height,
        })
    }
    pub fn encode(&mut self, frame: &Frame) -> Result<Vec<Bytes>> {
        let output = self.inner.encode(frame)?;
        self.pack(output)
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
    pub pixels: I420,
}

pub struct VideoDecoder {
    inner: Option<decode::Decoder>,
    session: Option<u64>,
    last: Option<u64>,
    waiting_key: bool,
    skipped_packets: u64,
    id: u64,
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
        }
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
            config.output = moq_video::Output::Cpu;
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
                Ok(Arc::new(DecodedVideoFrame {
                    id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
                    pixels: frame.surface.into_i420()?,
                }))
            })
            .collect()
    }
}

pub struct Player {
    sender: Option<mpsc::SyncSender<(Bytes, Instant)>>,
    latest: Arc<Mutex<Option<Arc<DecodedVideoFrame>>>>,
    pub stats: Arc<StreamStatistics>,
    pub errors: mpsc::Receiver<String>,
    thread: Option<std::thread::JoinHandle<()>>,
}
impl Player {
    pub fn new() -> Self {
        let (sender, receiver) = mpsc::sync_channel::<(Bytes, Instant)>(16);
        let latest = Arc::new(Mutex::new(None));
        let output = latest.clone();
        let stats = Arc::new(StreamStatistics::default());
        let counters = stats.clone();
        let (error_sender, errors) = mpsc::channel();
        let thread = std::thread::spawn(move || {
            let mut decoder = VideoDecoder::new();
            while let Ok((bytes, arrival)) = receiver.recv() {
                if arrival.elapsed() > Duration::from_millis(150) {
                    counters.late_skipped.fetch_add(1, Ordering::Relaxed);
                    decoder.waiting_key = true;
                    continue;
                }
                let previous_skips = decoder.skipped_packets;
                let decoded = decoder.decode(bytes);
                counters.keyframe_skipped.fetch_add(
                    decoder.skipped_packets.saturating_sub(previous_skips),
                    Ordering::Relaxed,
                );
                match decoded {
                    Ok(frames) => {
                        for frame in frames {
                            counters.record_frame(frame.pixels.width(), frame.pixels.height());
                            if output.lock().unwrap().replace(frame).is_some() {
                                counters
                                    .presentation_skipped
                                    .fetch_add(1, Ordering::Relaxed);
                            }
                        }
                    }
                    Err(error) => {
                        counters.decode_errors.fetch_add(1, Ordering::Relaxed);
                        decoder = VideoDecoder::new();
                        eprintln!("video decode: {error:#}");
                        let _ = error_sender.send(
                            "Не удалось прочитать видеопоток. Ожидаем следующий ключевой кадр"
                                .into(),
                        );
                    }
                }
            }
        });
        Self {
            sender: Some(sender),
            latest,
            stats,
            errors,
            thread: Some(thread),
        }
    }
    pub fn submit(&self, bytes: Bytes) {
        self.stats.record_packet(bytes.len());
        if let Some(sender) = &self.sender
            && matches!(
                sender.try_send((bytes, Instant::now())),
                Err(mpsc::TrySendError::Full(_))
            )
        {
            self.stats.queue_skipped.fetch_add(1, Ordering::Relaxed);
        }
    }
    pub fn take_latest(&self) -> Option<Arc<DecodedVideoFrame>> {
        self.latest.lock().unwrap().take()
    }
}
impl Drop for Player {
    fn drop(&mut self) {
        self.sender.take();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn full_decoder_queue_counts_only_rejected_packets() {
        let (sender, receiver) = mpsc::sync_channel(1);
        let (_, errors) = mpsc::channel();
        let player = Player {
            sender: Some(sender),
            latest: Arc::new(Mutex::new(None)),
            stats: Arc::new(StreamStatistics::default()),
            errors,
            thread: None,
        };
        player.submit(Bytes::from_static(b"first"));
        player.submit(Bytes::from_static(b"second"));
        assert_eq!(player.stats.queue_skipped.load(Ordering::Relaxed), 1);
        assert_eq!(receiver.try_recv().unwrap().0, Bytes::from_static(b"first"));
        assert!(receiver.try_recv().is_err());
    }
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
    #[test]
    fn video_packets_preserve_native_resolution_and_reject_bad_headers() {
        let packet = EncodedVideoPacket {
            session: 1,
            sequence: 0,
            timestamp: 0,
            width: 3840,
            height: 2160,
            keyframe: true,
            payload: Bytes::from_static(&[0, 0, 0, 1, 0x65, 1, 2]),
        };
        let bytes = packet.pack().unwrap();
        let read = EncodedVideoPacket::parse(bytes).unwrap();
        assert_eq!((read.width, read.height), (3840, 2160));
        assert!(read.keyframe);
        assert!(validate_dimensions(7680, 4320).is_err());
        assert!(validate_dimensions(1111, 777).is_err());
    }

    #[test]
    #[ignore = "Requires Windows GPU with hardware H.264 encoder and decoder"]
    fn hardware_4k60_roundtrip_benchmark() {
        let size = moq_video::Size::new(3840, 2160);
        let mut pixels = vec![128; I420::len(size).unwrap()];
        for (frame_index, pixel) in pixels[..(3840 * 2160)].iter_mut().enumerate() {
            *pixel = ((frame_index / 3840 + frame_index % 3840) % 200 + 16) as u8;
        }
        let surface = moq_video::Surface::I420(I420::new(size, pixels).unwrap());
        let mut encoder = VideoEncoder::new(3840, 2160, 60, 40).unwrap();
        let mut decoder = VideoDecoder::new();
        let start = Instant::now();
        let mut decoded = 0;
        let mut packets = 0;
        let mut frame = Frame::new(surface, moq_net::Timestamp::from_micros(0).unwrap());
        for frame_index in 0..180u64 {
            frame.timestamp =
                moq_net::Timestamp::from_micros(frame_index * 1_000_000 / 60).unwrap();
            for bytes in encoder.encode(&frame).unwrap() {
                packets += 1;
                for frame in decoder.decode(bytes).unwrap() {
                    assert_eq!(frame.pixels.size(), size);
                    decoded += 1;
                }
            }
        }
        for bytes in encoder.flush().unwrap() {
            for frame in decoder.decode(bytes).unwrap() {
                assert_eq!(frame.pixels.size(), size);
                decoded += 1;
            }
        }
        eprintln!(
            "4K60: {packets} packets, {decoded} decoded in {:.3}s = {:.1} fps",
            start.elapsed().as_secs_f64(),
            decoded as f64 / start.elapsed().as_secs_f64()
        );
        assert!(decoded >= 175, "Too many frames were lost");
    }

    #[test]
    #[ignore = "Requires Windows GPU; streams actual 4K H.264 over two P2P nodes"]
    fn hardware_4k60_p2p_delivery() {
        use crate::network::{self, Command, Event};
        let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join(format!("video-e2e-{}", network::random_id()));
        let host_settings = root.join("Host/Settings");
        let viewer_settings = root.join("Viewer/Settings");
        std::fs::create_dir_all(&host_settings).unwrap();
        std::fs::create_dir_all(&viewer_settings).unwrap();
        let host = network::start(host_settings, "Video host".into(), None, true);
        let invite = loop {
            if let Event::Ready { invite, .. } =
                host.events.recv_timeout(Duration::from_secs(10)).unwrap()
            {
                break invite;
            }
        };
        let viewer = network::start(
            viewer_settings,
            "Video viewer".into(),
            Some(invite.clone()),
            true,
        );
        loop {
            if let Event::Members(members) =
                viewer.events.recv_timeout(Duration::from_secs(10)).unwrap()
                && members.len() == 2
            {
                break;
            }
        }
        viewer
            .commands
            .blocking_send(Command::Watch {
                peer: invite.host.id.to_string(),
                enabled: true,
            })
            .unwrap();
        std::thread::sleep(Duration::from_millis(100));
        let player = Player::new();
        let stats = player.stats.clone();
        let (stop_sender, stop_receiver) = mpsc::channel();
        let receiver = std::thread::spawn(move || {
            while stop_receiver.try_recv().is_err() {
                if let Ok((_, bytes)) = viewer.screen_events.recv_timeout(Duration::from_millis(20))
                {
                    player.submit(bytes);
                }
                while let Ok(error) = player.errors.try_recv() {
                    eprintln!("P2P player: {error}");
                }
            }
        });
        let size = moq_video::Size::new(3840, 2160);
        let mut pixels = vec![128; I420::len(size).unwrap()];
        for (frame_index, pixel) in pixels[..3840 * 2160].iter_mut().enumerate() {
            *pixel = ((frame_index / 3840 + frame_index % 3840) % 200 + 16) as u8;
        }
        let mut frame = Frame::new(
            moq_video::Surface::I420(I420::new(size, pixels).unwrap()),
            moq_net::Timestamp::from_micros(0).unwrap(),
        );
        let mut encoder = VideoEncoder::new(3840, 2160, 60, 40).unwrap();
        let started = Instant::now();
        for frame_index in 0..180u64 {
            let due = started + Duration::from_nanos(frame_index * 1_000_000_000 / 60);
            std::thread::sleep(due.saturating_duration_since(Instant::now()));
            frame.timestamp =
                moq_net::Timestamp::from_micros(frame_index * 1_000_000 / 60).unwrap();
            for packet in encoder.encode(&frame).unwrap() {
                host.screen.blocking_send(packet).unwrap();
            }
        }
        for packet in encoder.flush().unwrap() {
            host.screen.blocking_send(packet).unwrap();
        }
        let deadline = Instant::now() + Duration::from_secs(3);
        while stats.frames.load(Ordering::Relaxed) < 180 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        let decoded = stats.frames.load(Ordering::Relaxed);
        eprintln!("{}", stats.details(false));
        eprintln!(
            "4K60 P2P: {decoded}/180 frames; measured {} fps; {}×{}",
            stats.frames_per_second.load(Ordering::Relaxed),
            stats.width.load(Ordering::Relaxed),
            stats.height.load(Ordering::Relaxed)
        );
        stop_sender.send(()).unwrap();
        receiver.join().unwrap();
        assert_eq!(
            (
                stats.width.load(Ordering::Relaxed),
                stats.height.load(Ordering::Relaxed)
            ),
            (3840, 2160)
        );
        assert!(
            decoded >= 175,
            "Too many video frames lost in local P2P stream: {decoded}"
        );
    }
}
