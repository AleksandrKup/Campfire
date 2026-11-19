use bytes::Bytes;
use moq_video::{Frame, I420};
use std::{
    sync::{atomic::Ordering, mpsc},
    time::{Duration, Instant},
};

use super::*;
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
fn hardware_4k60_p2p_delivery() {
    use crate::networking::room::{self, Command, Event};
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join(format!("video-e2e-{}", room::random_id()));
    let host_settings = root.join("Host/Settings");
    let viewer_settings = root.join("Viewer/Settings");
    std::fs::create_dir_all(&host_settings).unwrap();
    std::fs::create_dir_all(&viewer_settings).unwrap();
    let host =
        room::start_automatically_approved_fixture(host_settings, "Video host".into(), None, true);
    let invite = loop {
        if let Event::Ready { invite, .. } =
            host.events.recv_timeout(Duration::from_secs(10)).unwrap()
        {
            break invite;
        }
    };
    let viewer = room::start_automatically_approved_fixture(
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
            if let Ok((_, bytes)) = viewer.screen_events.recv_timeout(Duration::from_millis(20)) {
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
    let mut encoder = VideoEncoder::new(3840, 2160, 60, 40_000_000).unwrap();
    let started = Instant::now();
    for frame_index in 0..180u64 {
        let due = started + Duration::from_nanos(frame_index * 1_000_000_000 / 60);
        std::thread::sleep(due.saturating_duration_since(Instant::now()));
        frame.timestamp = moq_net::Timestamp::from_micros(frame_index * 1_000_000 / 60).unwrap();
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
