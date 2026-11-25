mod activation_probe;
mod isolated_process;
mod motion_quality;

use super::*;
use crate::media::codec_workers::CodecWorkers;
use moq_net::Timestamp;
use moq_video::{I420, Size};
use std::sync::mpsc;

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
fn decoder_reuse_requires_identical_complete_h264_parameter_sets() {
    let first = Bytes::from_static(&[0, 0, 1, 0x67, 1, 0, 0, 1, 0x68, 2, 0, 0, 1, 0x65, 3]);
    let other_picture =
        Bytes::from_static(&[0, 0, 0, 1, 0x67, 1, 0, 0, 1, 0x68, 2, 0, 0, 1, 0x65, 4]);
    let other_pps = Bytes::from_static(&[0, 0, 1, 0x67, 1, 0, 0, 1, 0x68, 5, 0, 0, 1, 0x65, 3]);
    let no_pps = Bytes::from_static(&[0, 0, 1, 0x67, 1, 0, 0, 1, 0x65, 3]);
    let parameters = h264_parameter_sets(&first).unwrap();
    assert_eq!(h264_parameter_sets(&other_picture), Some(parameters));
    assert_ne!(h264_parameter_sets(&other_pps), Some(parameters));
    assert_eq!(h264_parameter_sets(&no_pps), None);
}

#[test]
#[ignore = "Requires Windows hardware Media Foundation H.264 encode and native D3D11 decode"]
fn media_foundation_workers_reuse_compatible_4k_streams() -> Result<()> {
    crate::validate_ui_fixture_directory()?;
    let encoders = Arc::new(CodecWorkers::default());
    let decoders = Arc::new(CodecWorkers::default());
    let size = Size::new(3840, 2160);
    let mut previous_session: Option<u64> = None;
    let mut handles = Vec::new();
    for round in 0..14 {
        let luma = if round % 2 == 0 { 84 } else { 170 };
        let session = check_stream(&encoders, &decoders, size, luma)?;
        if let Some(previous) = previous_session {
            ensure!(
                session == previous.wrapping_add(1),
                "The 4K encoder was recreated"
            );
        }
        previous_session = Some(session);
        if round >= 1 {
            handles.push(process_handles()?);
        }
    }
    let baseline = handles[0];
    let peak = handles.iter().copied().max().unwrap();
    println!(
        "14 x 8 native 4K frames through two reusable workers. Post-close handles {handles:?}"
    );
    ensure!(
        peak <= baseline + 32,
        "Repeated compatible streams grew from {baseline} to {peak} handles"
    );

    check_stream(&encoders, &decoders, Size::new(1920, 1080), 120)?;
    encoders.release_idle();
    decoders.release_idle();
    Ok(())
}

fn check_stream(
    encoders: &Arc<CodecWorkers<VideoEncoder>>,
    decoders: &Arc<CodecWorkers<ReusableDecoder>>,
    size: Size,
    luma: u8,
) -> Result<u64> {
    let (encoded, receive_encoded) = mpsc::sync_channel(1);
    let sender = encoders.start(move |idle| {
        let _ = encoded.send(encode_stream(idle, size, luma));
    });
    let packets = receive_encoded.recv()??;
    drop(sender);

    let first = EncodedVideoPacket::parse(packets[0].clone())?;
    ensure!(first.keyframe && first.sequence == 0 && first.timestamp == 0);
    let session = first.session;
    for (index, bytes) in packets.iter().enumerate() {
        let packet = EncodedVideoPacket::parse(bytes.clone())?;
        ensure!(packet.session == session && packet.sequence == index as u64);
    }

    let (decoded, receive_decoded) = mpsc::sync_channel(1);
    let receiver = decoders.start(move |idle| {
        let _ = decoded.send(decode_stream(idle, size, luma, packets));
    });
    receive_decoded.recv()??;
    drop(receiver);
    Ok(session)
}

fn encode_stream(idle: &mut IdleCodec<VideoEncoder>, size: Size, luma: u8) -> Result<Vec<Bytes>> {
    let mut pixels = vec![128; I420::len(size)?];
    pixels[..(size.width * size.height) as usize].fill(luma);
    let mut frame = Frame::new(Surface::I420(I420::new(size, pixels)?), Timestamp::ZERO);
    let mut encoder =
        VideoEncoder::for_sharing(&frame, 60, 24_000_000, EncoderMode::Hardware, idle)?;
    ensure!(encoder.is_reusable(), "Expected Media Foundation");
    let packets = encode_frames(&mut encoder, &mut frame)?;
    idle.store(encoder);
    Ok(packets)
}

fn encode_frames(encoder: &mut VideoEncoder, frame: &mut Frame) -> Result<Vec<Bytes>> {
    let mut packets = Vec::new();
    for index in 0..8 {
        frame.timestamp = Timestamp::from_micros(index * 1_000_000 / 60)?;
        packets.extend(encoder.encode(frame)?);
    }
    packets.extend(encoder.drain_packets()?);
    ensure!(packets.len() == 8, "Expected eight encoded frames");
    Ok(packets)
}

#[test]
#[ignore = "Requires native Media Foundation H.264 and distinct D3D11 devices"]
fn sharing_reuses_a_texture_encoder_only_on_the_original_d3d11_device() -> Result<()> {
    crate::validate_ui_fixture_directory()?;
    let encoders = Arc::new(CodecWorkers::default());
    let (tested, results) = mpsc::sync_channel(1);
    let worker = encoders.start(move |idle| {
        let _ = tested.send(check_texture_devices(idle));
    });
    results.recv()??;
    drop(worker);
    encoders.release_idle();
    Ok(())
}

fn check_texture_devices(idle: &mut IdleCodec<VideoEncoder>) -> Result<()> {
    let packets = encode_stream(idle, Size::new(640, 360), 115)?;
    let mut first = decode_native_frame(&packets)?;
    let mut other = decode_native_frame(&packets)?;
    let first_device = EncoderInput::from_surface(&first.surface)?;
    ensure!(
        !first_device.matches(&other.surface),
        "The fixture must use two distinct devices"
    );

    let mut encoder =
        VideoEncoder::for_sharing(&first, 60, 8_000_000, EncoderMode::Hardware, idle)?;
    let original_session = encoder.session;
    encode_frames(&mut encoder, &mut first)?;
    idle.store(encoder);

    let mut resumed =
        VideoEncoder::for_sharing(&first, 60, 8_000_000, EncoderMode::Hardware, idle)?;
    ensure!(resumed.session == original_session.wrapping_add(1));
    let resumed_packets = encode_frames(&mut resumed, &mut first)?;
    let first_packet = EncodedVideoPacket::parse(resumed_packets[0].clone())?;
    ensure!(first_packet.sequence == 0 && first_packet.keyframe);
    ensure!(!resumed.matches_input(&other));
    let resumed_session = resumed.session;
    idle.store(resumed);

    let mut replacement =
        VideoEncoder::for_sharing(&other, 60, 8_000_000, EncoderMode::Hardware, idle)?;
    ensure!(replacement.session != resumed_session.wrapping_add(1));
    ensure!(replacement.matches_input(&other) && !replacement.matches_input(&first));
    let replacement_packets = encode_frames(&mut replacement, &mut other)?;
    let first_packet = EncodedVideoPacket::parse(replacement_packets[0].clone())?;
    ensure!(first_packet.sequence == 0 && first_packet.keyframe);
    Ok(())
}

fn decode_native_frame(packets: &[Bytes]) -> Result<Frame> {
    let mut decoder = VideoDecoder::new();
    for packet in packets {
        if let Some(frame) = decoder.decode(packet.clone())?.pop() {
            let frame = Arc::into_inner(frame).context("Synthetic frame is still shared")?;
            ensure!(frame.surface.native().is_some(), "Expected native NV12");
            let crate::media::video::Picture::Local(surface) = frame.surface else {
                anyhow::bail!("Expected local decoder surface")
            };
            return Ok(Frame::new(surface, Timestamp::ZERO));
        }
    }
    anyhow::bail!("No synthetic texture was decoded")
}

fn decode_stream(
    idle: &mut IdleCodec<ReusableDecoder>,
    size: Size,
    luma: u8,
    packets: Vec<Bytes>,
) -> Result<()> {
    let mut decoder = VideoDecoder::new();
    let mut checked = 0;
    for packet in packets {
        for frame in decoder.decode_packet(packet, Some(idle))? {
            ensure!(frame.size() == size && frame.surface.native().is_some());
            if checked == 0 {
                let pixels = frame.surface.to_i420()?;
                ensure!(
                    pixels.y()[0].abs_diff(luma) < 12,
                    "Decoded a stale first frame"
                );
            }
            checked += 1;
        }
    }
    ensure!(checked == 8, "Decoded {checked} of eight frames");
    decoder.park(idle);
    Ok(())
}

fn process_handles() -> Result<u32> {
    use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessHandleCount};
    let mut handles = 0;
    unsafe { GetProcessHandleCount(GetCurrentProcess(), &mut handles)? };
    Ok(handles)
}

#[test]
#[ignore = "Explicit five-minute Media Foundation expiry resource probe; synthetic 4K, no capture"]
fn expired_media_foundation_codecs_do_not_accumulate_process_handles() -> Result<()> {
    crate::validate_ui_fixture_directory()?;
    let encoders = Arc::new(CodecWorkers::default());
    let decoders = Arc::new(CodecWorkers::default());
    let mut samples = Vec::new();
    let started = std::time::Instant::now();
    for round in 0..10 {
        check_stream(
            &encoders,
            &decoders,
            Size::new(3840, 2160),
            if round % 2 == 0 { 84 } else { 170 },
        )?;
        // Exercise the real production timeout, rather than retaining open MFTs
        // or changing the pool timeout just to make the probe pass sooner.
        std::thread::sleep(std::time::Duration::from_secs(31));
        let handles = process_handles()?;
        println!(
            "CAMPFIRE_CODEC_EXPIRY_SAMPLE {}",
            serde_json::json!({
                "round": round,
                "elapsed_milliseconds": started.elapsed().as_millis(),
                "handles": handles,
                "idle_seconds": 31,
                "scope": "synthetic_codec_only_no_capture_or_presentation"
            })
        );
        if round >= 1 {
            samples.push(handles);
        }
    }
    encoders.release_idle();
    decoders.release_idle();
    let baseline = samples[0];
    let peak = samples.iter().copied().max().unwrap();
    println!("Codec expiry post-close handles: {samples:?}");
    ensure!(
        peak <= baseline + 32,
        "Expired codecs accumulated handles: baseline {baseline}, peak {peak}"
    );
    Ok(())
}
