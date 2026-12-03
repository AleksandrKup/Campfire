use super::*;
use campfire_application::playback::StreamCodec;
use moq_video::{I420, Size};

fn h264_packet(width: u32, height: u32) -> Result<EncodedVideoPacket> {
    let size = Size::new(width, height);
    let pixels = I420::new(size, vec![128; I420::len(size)?])?;
    let frame = Frame::new(Surface::I420(pixels), moq_net::Timestamp::ZERO);
    let mut encoder = VideoEncoder::with_mode(width, height, 30, 2_000_000, EncoderMode::Software)?;
    let mut packets = encoder.encode(&frame)?;
    packets.extend(encoder.drain_packets()?);
    packets
        .into_iter()
        .map(EncodedVideoPacket::parse)
        .find_map(|packet| packet.ok().filter(|packet| packet.keyframe))
        .context("Software encoder returned no keyframe")
}

fn units(payload: &Bytes) -> Vec<Bytes> {
    let mut payload = payload.clone();
    let mut iterator = moq_mux::codec::annexb::NalIterator::new(&mut payload);
    let mut result = iterator
        .by_ref()
        .map(|unit| unit.unwrap())
        .collect::<Vec<_>>();
    result.extend(iterator.flush().unwrap());
    result
}

fn payload(units: impl IntoIterator<Item = Bytes>) -> Bytes {
    let mut result = Vec::new();
    for unit in units {
        result.extend_from_slice(&[0, 0, 1]);
        result.extend_from_slice(&unit);
    }
    result.into()
}

pub fn changed_video_parameters_are_rejected_before_decode_on_key_and_delta_frames() -> Result<()> {
    let first = h264_packet(640, 360)?;
    let larger = h264_packet(1280, 720)?;
    let large_sps = units(&larger.payload)
        .into_iter()
        .find(|unit| unit[0] & 31 == 7)
        .unwrap();
    for keyframe in [false, true] {
        let mut decoder = VideoDecoder::new();
        decoder.prefer_software_h264(true);
        assert!(!decoder.decode(first.pack()?)?.is_empty());
        let mut packet = first.clone();
        packet.sequence += 1;
        packet.keyframe = keyframe;
        let mut parameters = units(&first.payload)
            .into_iter()
            .filter(|unit| matches!(unit[0] & 31, 7 | 8))
            .collect::<Vec<_>>();
        // A valid first SPS must not hide another, larger SPS in the same access unit.
        parameters.push(large_sps.clone());
        parameters.push(if keyframe {
            Bytes::from_static(&[0x65, 0x80])
        } else {
            Bytes::from_static(&[0x41, 0x80])
        });
        packet.payload = payload(parameters);
        let error = decoder
            .decode(packet.pack()?)
            .err()
            .expect("Invalid parameters must be rejected");
        assert!(
            !error.is::<DecoderBackendFailure>(),
            "Invalid SPS reached a native decoder: {error:#}"
        );
        assert_eq!(decoder.last, Some(first.sequence));
    }
    // PPS-only changes cannot sneak in through a delta frame even with a valid size.
    let mut decoder = VideoDecoder::new();
    decoder.prefer_software_h264(true);
    decoder.decode(first.pack()?)?;
    let mut packet = first.clone();
    packet.sequence += 1;
    packet.keyframe = false;
    packet.payload = payload([
        Bytes::from_static(&[0x68, 0xff, 0xff]),
        Bytes::from_static(&[0x41, 0x80]),
    ]);
    let error = decoder
        .decode(packet.pack()?)
        .err()
        .expect("Invalid parameters must be rejected");
    assert!(error.to_string().contains("без ключевого кадра"));
    assert_eq!(decoder.last, Some(first.sequence));

    let hevc = EncodedVideoPacket::parse(Bytes::from_static(include_bytes!("../hevc-probe.cfv")))?;
    PacketParameters::inspect(&hevc)?.require_complete()?;
    // Exercise HEVC validation without needing an HEVC device on the test host.
    let mut decoder = VideoDecoder::new();
    decoder.session = Some(hevc.session);
    decoder.last = Some(hevc.sequence);
    decoder.waiting_key = false;
    decoder.parameters = PacketParameters::inspect(&hevc)?;
    let mut changed_vps = units(&hevc.payload)
        .into_iter()
        .find(|unit| (unit[0] >> 1) & 63 == 32)
        .unwrap()
        .to_vec();
    changed_vps.push(0x80);
    let mut packet = hevc.clone();
    packet.sequence += 1;
    packet.keyframe = false;
    packet.payload = payload([
        Bytes::from(changed_vps),
        Bytes::from_static(&[0x02, 0x01, 0x80]),
    ]);
    let error = decoder
        .decode(packet.pack()?)
        .err()
        .expect("Invalid parameters must be rejected");
    assert!(error.to_string().contains("без ключевого кадра"));
    assert_eq!(decoder.last, Some(hevc.sequence));
    for keyframe in [true, false] {
        let mut wrong_size = hevc.clone();
        wrong_size.width *= 2;
        wrong_size.keyframe = keyframe;
        let mut parameters = units(&hevc.payload)
            .into_iter()
            .filter(|unit| matches!((unit[0] >> 1) & 63, 32..=34))
            .collect::<Vec<_>>();
        parameters.push(if keyframe {
            Bytes::from_static(&[0x26, 0x01, 0x80])
        } else {
            Bytes::from_static(&[0x02, 0x01, 0x80])
        });
        wrong_size.payload = payload(parameters);
        assert!(PacketParameters::inspect(&wrong_size).is_err());
    }
    Ok(())
}

pub fn h264_backend_failure_selects_working_software_without_misclassifying_data() -> Result<()> {
    let native_failure = anyhow::Error::new(DecoderBackendFailure(anyhow::anyhow!(
        "Synthetic DXVA failure"
    )));
    assert!(super::super::player::needs_software_fallback(
        Some(StreamCodec::H264),
        &native_failure
    ));
    assert!(!super::super::player::needs_software_fallback(
        Some(StreamCodec::H265),
        &native_failure
    ));
    assert!(!super::super::player::needs_software_fallback(
        Some(StreamCodec::H264),
        &anyhow::anyhow!("Rejected SPS")
    ));
    let broken_pipe = anyhow::Error::new(std::io::Error::from(std::io::ErrorKind::BrokenPipe));
    assert!(super::super::player::needs_software_fallback(
        Some(StreamCodec::H264),
        &broken_pipe
    ));
    let packet = h264_packet(640, 360)?;
    let mut decoder = VideoDecoder::new();
    decoder.prefer_software_h264(super::super::player::needs_software_fallback(
        Some(StreamCodec::H264),
        &native_failure,
    ));
    let frames = decoder.decode(packet.pack()?)?;
    assert!(!frames.is_empty());
    assert_eq!(decoder.inner.as_ref().unwrap().inner.name(), "openh264");
    assert_eq!(frames[0].surface().width(), 640);
    Ok(())
}

#[derive(Default)]
struct Bits(Vec<bool>);
impl Bits {
    fn value(&mut self, value: u32, width: u32) {
        for bit in (0..width).rev() {
            self.0.push(value & (1 << bit) != 0);
        }
    }
    fn unsigned(&mut self, value: u32) {
        let value = value + 1;
        let width = 32 - value.leading_zeros();
        self.0
            .extend(std::iter::repeat_n(false, (width - 1) as usize));
        self.value(value, width);
    }
    fn nal(mut self, header: &[u8]) -> Bytes {
        self.0.push(true);
        while !self.0.len().is_multiple_of(8) {
            self.0.push(false);
        }
        let mut result = header.to_vec();
        let mut zeros = 0;
        for byte in self.0.as_chunks::<8>().0.iter().map(|bits| {
            bits.iter()
                .fold(0u8, |byte, bit| (byte << 1) | u8::from(*bit))
        }) {
            if zeros == 2 && byte <= 3 {
                result.push(3);
                zeros = 0;
            }
            result.push(byte);
            zeros = if byte == 0 { zeros + 1 } else { 0 };
        }
        result.into()
    }
}

pub fn cropped_sps_cannot_hide_oversized_coded_surfaces() -> Result<()> {
    let mut packet = h264_packet(640, 360)?;
    let mut bits = Bits::default();
    bits.value(66, 8);
    bits.value(0, 8);
    bits.value(51, 8);
    for value in [0, 0, 0, 0, 1] {
        bits.unsigned(value);
    }
    bits.value(0, 1);
    bits.unsigned(511);
    bits.unsigned(511); // 8192 x 8192 coded pixels
    bits.value(1, 1);
    bits.value(1, 1);
    bits.value(1, 1);
    for crop in [0, (8192 - 640) / 2, 0, (8192 - 360) / 2] {
        bits.unsigned(crop);
    }
    bits.value(0, 1);
    let sps = bits.nal(&[0x67]);
    let display = moq_mux::codec::h264::config(&payload([sps.clone()]))?;
    assert_eq!(
        (display.coded_width, display.coded_height),
        (Some(640), Some(360))
    );
    assert!(parameters::validate_coded_surface(&packet, &sps).is_err());

    packet.codec = VideoCodec::H265;
    let mut bits = Bits::default();
    bits.value(1, 8); // one nested temporal layer, VPS 0
    bits.value(1, 8); // general profile
    for _ in 0..10 {
        bits.value(0, 8);
    }
    bits.value(120, 8); // level completes the 96-bit profile_tier_level
    bits.unsigned(0);
    bits.unsigned(1);
    bits.unsigned(8192);
    bits.unsigned(8192);
    bits.value(1, 1);
    for crop in [0, (8192 - 640) / 2, 0, (8192 - 360) / 2] {
        bits.unsigned(crop);
    }
    bits.unsigned(0);
    bits.unsigned(0);
    let sps = bits.nal(&[0x42, 0x01]);
    assert_eq!(parameters::hevc_coded_size(&sps)?, (8192, 8192));
    assert!(parameters::validate_coded_surface(&packet, &sps).is_err());
    Ok(())
}
