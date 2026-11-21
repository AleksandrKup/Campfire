use bytes::Bytes;
use moq_video::{Frame, I420};
use std::time::Instant;

use super::*;

mod p2p;
#[cfg(windows)]
pub(crate) use p2p::joined_video_room;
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
