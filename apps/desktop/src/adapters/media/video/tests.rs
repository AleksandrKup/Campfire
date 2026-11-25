use bytes::Bytes;
use moq_video::{Frame, I420};
use std::time::Instant;

use super::*;

mod p2p;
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
    let mut encoder = VideoEncoder::new(3840, 2160, 60, 40_000_000).unwrap();
    let mut decoder = VideoDecoder::new();
    let start = Instant::now();
    let mut decoded = 0;
    let mut packets = 0;
    let mut frame = Frame::new(surface, moq_net::Timestamp::from_micros(0).unwrap());
    for frame_index in 0..180u64 {
        frame.timestamp = moq_net::Timestamp::from_micros(frame_index * 1_000_000 / 60).unwrap();
        for bytes in encoder.encode(&frame).unwrap() {
            packets += 1;
            for frame in decoder.decode(bytes).unwrap() {
                assert_eq!(frame.size(), size);
                decoded += 1;
            }
        }
    }
    for bytes in encoder.flush().unwrap() {
        for frame in decoder.decode(bytes).unwrap() {
            assert_eq!(frame.size(), size);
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
fn hardware_4k60_p2p_delivery() -> anyhow::Result<()> {
    p2p::verify_steady_delivery()
}

#[test]
#[ignore = "Requires Windows GPU; overloads a synthetic 4K P2P receiver and measures recovery"]
fn hardware_4k60_p2p_recovers_after_receive_burst() -> anyhow::Result<()> {
    p2p::verify_burst_recovery()
}

#[cfg(target_os = "linux")]
#[test]
fn received_keyframe_preview_decodes_in_the_codec_worker() -> anyhow::Result<()> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    // One 64 × 64 red IDR frame and its SPS/PPS, encoded from a synthetic color source.
    let packet = EncodedVideoPacket {
        session: 1,
        sequence: 0,
        timestamp: 0,
        width: 64,
        height: 64,
        keyframe: true,
        payload: STANDARD.decode("AAAAAWdCwArcQmwEQAAAAwBAAAADAKPEieAAAAABaM4PyAAAAWWIhDoRigACGPHAAED2OAAIeUnJyddddddddddddeA=")?.into(),
    };
    let preview = decode_share_preview(packet.pack()?)?;
    assert_eq!((preview.width, preview.height), (64, 64));
    assert!(
        preview
            .rgba
            .as_chunks::<4>()
            .0
            .iter()
            .all(|pixel| pixel[0] > 200 && pixel[1] < 50 && pixel[2] < 50 && pixel[3] == 255)
    );
    Ok(())
}
