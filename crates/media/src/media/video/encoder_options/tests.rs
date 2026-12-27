use super::*;
use crate::media::video::{EncodedVideoPacket, VideoEncoder};
use moq_video::{Frame, I420, Size, Surface, decode};

pub fn explicit_software_encoder_and_decoder_preserve_frames_without_gpu() {
    let size = Size::new(640, 360);
    let surface = Surface::I420(I420::new(size, vec![128; I420::len(size).unwrap()]).unwrap());
    let mut encoder =
        VideoEncoder::with_mode(640, 360, 60, 2_000_000, EncoderMode::Software).unwrap();
    assert_eq!(encoder.backend_name(), "openh264");
    encoder.set_bitrate(1_000_000).unwrap();
    let mut packets = Vec::new();
    let mut frame = Frame::new(surface, moq_net::Timestamp::from_micros(0).unwrap());
    for index in 0..6 {
        frame.timestamp = moq_net::Timestamp::from_micros(index * 1_000_000 / 60).unwrap();
        packets.extend(encoder.encode(&frame).unwrap());
    }
    packets.extend(encoder.flush().unwrap());
    assert_eq!(packets.len(), 6);
    let first = EncodedVideoPacket::parse(packets[0].clone()).unwrap();
    assert!(first.keyframe);
    let catalog = moq_mux::codec::h264::config(&first.payload).unwrap();
    let mut configuration = decode::Config::new();
    configuration.kind = decode::Kind::Software;
    let mut decoder = decode::Decoder::new(&catalog, &configuration).unwrap();
    let mut decoded_count = 0;
    for (sequence, bytes) in packets.into_iter().enumerate() {
        let packet = EncodedVideoPacket::parse(bytes).unwrap();
        assert_eq!((packet.width, packet.height), (640, 360));
        assert_eq!(packet.sequence, sequence as u64);
        for frame in decoder
            .decode(
                &packet.payload,
                moq_net::Timestamp::from_micros(packet.timestamp).unwrap(),
                packet.keyframe,
            )
            .unwrap()
        {
            assert_eq!(frame.size(), size);
            decoded_count += 1;
        }
    }
    assert_eq!(decoded_count, 6);
}

#[cfg(target_os = "linux")]
pub fn linux_codec_worker_decodes_packets_without_stdout_interference() -> anyhow::Result<()> {
    use crate::media::codec_process::{Control, RemoteDecoder};

    let size = Size::new(640, 360);
    let surface = Surface::I420(I420::new(size, vec![128; I420::len(size)?])?);
    let mut encoder = VideoEncoder::with_mode(640, 360, 30, 1_000_000, EncoderMode::Software)?;
    let mut frame = Frame::new(surface, moq_net::Timestamp::from_micros(0)?);
    let mut packets = Vec::new();
    for index in 0..12 {
        frame.timestamp = moq_net::Timestamp::from_micros(index * 33_333)?;
        packets.extend(encoder.encode(&frame)?);
    }
    packets.extend(encoder.flush()?);
    assert_eq!(packets.len(), 12);
    let control = Control::default();
    let mut decoder = RemoteDecoder::start(&control)?;
    let first = decoder.decode(&packets[0], false)?;
    assert_eq!(first.frames, 1);
    let frame = first.frame.unwrap();
    assert_eq!(frame.size(), size);
    let mut previous = frame.timestamp_us;
    for packet in &packets[1..] {
        let decoded = decoder.decode(packet, false)?;
        assert_eq!(decoded.skipped, 0);
        if let Some(frame) = decoded.frame {
            assert_eq!(frame.size(), size);
            assert!(frame.timestamp_us > previous);
            previous = frame.timestamp_us;
        }
    }
    assert!(previous > frame.timestamp_us);
    Ok(())
}

pub fn old_profiles_keep_hardware_and_explicit_software_survives_reload() {
    assert_eq!(EncoderMode::default(), EncoderMode::Hardware);
    assert!(matches!(
        encoder_kind(EncoderMode::Hardware),
        moq_video::encode::Kind::Hardware
    ));
    assert!(matches!(
        encoder_kind(EncoderMode::Software),
        moq_video::encode::Kind::Software
    ));
    let saved = serde_json::to_string(&EncoderMode::Software).unwrap();
    assert_eq!(
        serde_json::from_str::<EncoderMode>(&saved).unwrap(),
        EncoderMode::Software
    );
}

pub fn software_4k60_packets_decode_at_native_resolution() {
    let size = Size::new(3840, 2160);
    let surface = Surface::I420(I420::new(size, vec![128; I420::len(size).unwrap()]).unwrap());
    let mut encoder =
        VideoEncoder::with_mode(3840, 2160, 60, 40_000_000, EncoderMode::Software).unwrap();
    assert_eq!(encoder.backend_name(), "openh264");
    let mut decoder = crate::media::video::VideoDecoder::new();
    let mut frame = Frame::new(surface, moq_net::Timestamp::from_micros(0).unwrap());
    let mut packets = Vec::new();
    let started = std::time::Instant::now();
    for index in 0..12 {
        frame.timestamp = moq_net::Timestamp::from_micros(index * 1_000_000 / 60).unwrap();
        packets.extend(encoder.encode(&frame).unwrap());
    }
    packets.extend(encoder.flush().unwrap());
    let mut decoded_count = 0;
    for packet in packets {
        for frame in decoder.decode(packet).unwrap() {
            assert_eq!(frame.size(), size);
            decoded_count += 1;
        }
    }
    assert!(decoded_count >= 10);
    println!(
        "OpenH264 4K60 target: {decoded_count}/12 decoded at 3840x2160 in {:.3}s; no realtime throughput guarantee",
        started.elapsed().as_secs_f64()
    );
}

pub fn local_graphics_adapters_are_reported_without_device_identifiers() {
    let adapters = adapters().unwrap();
    assert!(!adapters.is_empty());
    for adapter in adapters {
        println!(
            "{}: {} MiB, software={}",
            adapter.name, adapter.dedicated_mebibytes, adapter.software
        );
        assert!(!adapter.name.is_empty());
        let value = serde_json::to_value(adapter).unwrap();
        assert_eq!(value.as_object().unwrap().len(), 3);
    }
}

#[cfg(windows)]
pub fn hardware_hevc_roundtrip() -> anyhow::Result<()> {
    anyhow::ensure!(
        crate::media::video::supports_hevc_decode(),
        "Real HEVC decoder probe failed"
    );
    hevc_roundtrip(Size::new(640, 360))?;
    hevc_roundtrip(Size::new(3840, 2160))
}

#[cfg(windows)]
fn hevc_roundtrip(size: Size) -> anyhow::Result<()> {
    use crate::media::codec_process::{Control, PresentationDevices, RemoteDecoder};
    use campfire_networking::video_wire::VideoCodec;
    use std::sync::Arc;
    let mut frame = Frame::new(
        Surface::I420(I420::new(size, vec![128; I420::len(size)?])?),
        moq_net::Timestamp::from_micros(0)?,
    );
    let mut encoder = VideoEncoder::with_mode(
        size.width,
        size.height,
        60,
        40_000_000,
        EncoderMode::HardwareHevc,
    )?;
    let mut packets = Vec::new();
    for number in 0..12 {
        frame.timestamp = moq_net::Timestamp::from_micros(number * 16_667)?;
        packets.extend(encoder.encode(&frame)?);
    }
    packets.extend(encoder.flush()?);
    anyhow::ensure!(packets.len() == 12);
    let first = EncodedVideoPacket::parse(packets[0].clone())?;
    anyhow::ensure!(first.codec == VideoCodec::H265 && first.keyframe);
    campfire_networking::test_support::validate_ui_fixture_directory()?;
    let settings = campfire_infrastructure::storage::test_fixture_root();
    std::fs::write(settings.join("hevc-probe.cfv"), &packets[0])?;
    let control = Control::default();
    let mut decoder = RemoteDecoder::start(&control, Arc::new(PresentationDevices::default()))?;
    let mut decoded = 0;
    let mut previous = None;
    for (index, packet) in packets.into_iter().enumerate() {
        let output = decoder.decode(&packet, false)?;
        if index == 0 {
            anyhow::ensure!(output.frames == 1, "First HEVC keyframe was not displayed");
        }
        decoded += output.frames;
        if let Some(frame) = output.frame {
            anyhow::ensure!(frame.size() == size);
            anyhow::ensure!(previous.is_none_or(|last| frame.timestamp_us > last));
            previous = Some(frame.timestamp_us);
        }
    }
    anyhow::ensure!(decoded > 1);
    let mut fallback = VideoEncoder::with_mode(
        size.width,
        size.height,
        60,
        4_000_000,
        EncoderMode::Software,
    )?;
    let mut fallback_packets = fallback.encode(&frame)?;
    fallback_packets.extend(fallback.flush()?);
    let mut fallback_decoded = 0;
    for packet in fallback_packets {
        fallback_decoded += decoder.decode(&packet, false)?.frames;
    }
    anyhow::ensure!(fallback_decoded > 0, "H.264 did not recover after H.265");
    println!(
        "HEVC {}x{} at 60 FPS target: {decoded} frames; H.264 fallback: {fallback_decoded}",
        size.width, size.height
    );
    Ok(())
}
