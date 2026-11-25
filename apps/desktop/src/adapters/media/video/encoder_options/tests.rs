use super::*;
use crate::media::video::{EncodedVideoPacket, VideoEncoder};
use moq_video::{Frame, I420, Size, Surface, decode};

#[test]
fn explicit_software_encoder_and_decoder_preserve_frames_without_gpu() {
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
#[test]
fn linux_codec_worker_decodes_packets_without_stdout_interference() -> anyhow::Result<()> {
    use crate::media::codec_process::{Control, RemoteDecoder};

    let size = Size::new(640, 360);
    let surface = Surface::I420(I420::new(size, vec![128; I420::len(size)?])?);
    let mut encoder = VideoEncoder::with_mode(640, 360, 30, 1_000_000, EncoderMode::Software)?;
    let frame = Frame::new(surface, moq_net::Timestamp::from_micros(0)?);
    let mut packets = encoder.encode(&frame)?;
    packets.extend(encoder.flush()?);
    assert_eq!(packets.len(), 1);
    let control = Control::default();
    let mut decoder = RemoteDecoder::start(&control)?;
    let decoded = decoder.decode(&packets[0], false)?;
    assert_eq!(decoded.frames, 1);
    assert_eq!(decoded.frame.unwrap().size(), size);
    Ok(())
}

#[test]
fn old_profiles_keep_hardware_and_explicit_software_survives_reload() {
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

#[test]
#[ignore = "Explicit synthetic 4K software encode with real hardware decode; no capture"]
fn software_4k60_packets_decode_at_native_resolution() {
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

#[test]
#[ignore = "Explicit read-only DXGI enumeration; no screen or media devices"]
fn local_graphics_adapters_are_reported_without_device_identifiers() {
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
