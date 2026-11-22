use super::*;
use image::GrayImage;
use std::time::{Duration, Instant};

const WIDTH: usize = 1920;
const HEIGHT: usize = 1080;
const TILE: usize = 2048;
const FRAMES: usize = 120;

// The standalone reference page uses the same integer texture and camera positions.
fn noise(x: usize, y: usize) -> u8 {
    let mut h = (x as u32).wrapping_mul(0x1f123bb5) ^ (y as u32).wrapping_mul(0x05491333);
    h = (h ^ (h >> 16)).wrapping_mul(0x45d9f3b);
    (h >> 24) as u8
}

fn reference_texture() -> Vec<u8> {
    (0..TILE * HEIGHT)
        .map(|i| {
            let (x, y) = (i % TILE, i / TILE);
            16 + noise(x / 31, y / 31) / 4 + noise(x / 7, y / 7) / 3 + noise(x / 2, y / 2) / 4
        })
        .collect()
}

fn reference_frame(texture: &[u8], index: usize) -> Result<I420> {
    let size = Size::new(WIDTH as u32, HEIGHT as u32);
    let mut data = vec![128; I420::len(size)?];
    let (rows, _) = data[..WIDTH * HEIGHT].as_chunks_mut::<WIDTH>();
    for (y, row) in rows.iter_mut().enumerate() {
        let start = (index * (7 + y / 90)) % TILE;
        let first = WIDTH.min(TILE - start);
        let source = &texture[y * TILE..(y + 1) * TILE];
        row[..first].copy_from_slice(&source[start..start + first]);
        row[first..].copy_from_slice(&source[..WIDTH - first]);
        if (16..48).contains(&y) {
            for bit in 0..7 {
                row[16 + 32 * bit..48 + 32 * bit].fill(if index & (1 << bit) == 0 {
                    24
                } else {
                    224
                });
            }
        }
    }
    Ok(I420::new(size, data)?)
}

fn marker(luma: &[u8]) -> usize {
    (0..7).fold(0, |index, bit| {
        index | (usize::from(luma[32 * WIDTH + 32 + 32 * bit] > 124) << bit)
    })
}

#[test]
#[ignore = "Native 1080p60 motion, isolated decoder process, paired packet arrivals and a 60 Hz consumer"]
fn paired_motion_packets_keep_their_individual_playout_times() -> Result<()> {
    crate::validate_ui_fixture_directory()?;
    let texture = reference_texture();
    let mut encoder = VideoEncoder::new(WIDTH as u32, HEIGHT as u32, 60, 96_000_000)?;
    let mut packets = Vec::new();
    for index in 0..FRAMES {
        let frame = Frame::new(
            Surface::I420(reference_frame(&texture, index)?),
            Timestamp::from_micros(index as u64 * 1_000_000 / 60)?,
        );
        packets.extend(encoder.encode(&frame)?);
    }
    packets.extend(encoder.flush()?);
    ensure!(packets.len() == FRAMES);
    for streams in [1, 2] {
        check_playout(&packets, streams)?;
    }
    Ok(())
}

fn check_playout(packets: &[Bytes], streams: usize) -> Result<()> {
    let mut consumers = Vec::new();
    for _ in 0..streams {
        let player = crate::media::video::Player::new();
        player.submit(packets[0].clone());
        let deadline = Instant::now() + Duration::from_secs(5);
        while player.take_latest().is_none() {
            ensure!(Instant::now() < deadline, "Decoder warmup timed out");
            std::thread::sleep(Duration::from_millis(1));
        }
        consumers.push((player, 0u64, None));
    }
    let start = Instant::now();
    for tick in 0..FRAMES + 8 {
        let deadline = start + Duration::from_micros(tick as u64 * 1_000_000 / 60);
        std::thread::sleep(deadline.saturating_duration_since(Instant::now()));
        for (player, presented, last_frame) in &mut consumers {
            if tick < FRAMES && tick.is_multiple_of(2) {
                player.submit(packets[tick].clone());
                player.submit(packets[tick + 1].clone());
            }
            if let Some(frame) = player.take_latest() {
                ensure!(frame.size() == Size::new(WIDTH as u32, HEIGHT as u32));
                ensure!(last_frame.is_none_or(|last| last < frame.id));
                *last_frame = Some(frame.id);
                *presented += 1;
            }
        }
    }
    for (player, presented, _) in consumers {
        let decoded = player.stats.frames.load(Ordering::Relaxed) - 1;
        let replaced = player.stats.presentation_skipped.load(Ordering::Relaxed);
        println!(
            "Motion streams={streams} packets={} decoded={decoded} taken_at_60hz={presented} replaced={replaced} actual_mbps={:.1}",
            packets.len(),
            packets.iter().map(Bytes::len).sum::<usize>() as f64 * 8.0 * 60.0
                / (FRAMES as f64 * 1_000_000.0)
        );
        ensure!(decoded == FRAMES as u64 && presented + replaced == decoded);
        ensure!(
            presented >= 110,
            "Paired delivery collapsed distinct frames at playout"
        );
    }
    Ok(())
}

#[test]
#[ignore = "1080p60 hardware H.264 quality comparison; synthetic camera pan, no capture or network"]
fn compare_identical_pan_before_and_after_h264() -> Result<()> {
    crate::validate_ui_fixture_directory()?;
    let out = crate::storage::DataPaths::initialize()?
        .settings
        .join("Diagnostics");
    let texture = reference_texture();
    let mut previous_measurement = None;
    for bitrate in [2_000_000, 12_000_000] {
        let mut encoder = VideoEncoder::new(WIDTH as u32, HEIGHT as u32, 60, bitrate)?;
        let mut packets = Vec::new();
        for index in 0..FRAMES {
            let frame = Frame::new(
                Surface::I420(reference_frame(&texture, index)?),
                Timestamp::from_micros(index as u64 * 1_000_000 / 60)?,
            );
            packets.extend(encoder.encode(&frame)?);
        }
        packets.extend(encoder.flush()?);
        let bytes = packets.iter().map(Bytes::len).sum::<usize>();
        let mut decoder = VideoDecoder::new();
        let mut seen = [false; FRAMES];
        let mut squared_error = 0u64;
        let mut compared = 0u64;
        for packet in packets {
            for frame in decoder.decode(packet)? {
                ensure!(frame.size() == Size::new(WIDTH as u32, HEIGHT as u32));
                let decoded = frame.surface.to_i420()?;
                let index = marker(decoded.y());
                ensure!(
                    index < FRAMES && !seen[index],
                    "Unreadable or duplicate frame marker {index}"
                );
                seen[index] = true;
                if ![29, 59, 89, 119].contains(&index) {
                    continue;
                }
                let original = reference_frame(&texture, index)?;
                for (&a, &b) in original.y().iter().zip(decoded.y()).skip(48 * WIDTH) {
                    squared_error += u64::from(a.abs_diff(b)).pow(2);
                    compared += 1;
                }
                if index == 59 {
                    for (label, plane) in [("original", original.y()), ("decoded", decoded.y())] {
                        GrayImage::from_raw(WIDTH as u32, HEIGHT as u32, plane.to_vec())
                            .context("Unexpected luma dimensions")?
                            .save(out.join(format!("pan-59-{bitrate}-{label}.png")))?;
                    }
                }
            }
        }
        ensure!(
            seen.into_iter().all(|v| v),
            "Did not receive all numbered frames"
        );
        let mse = squared_error as f64 / compared as f64;
        if let Some((previous_bytes, previous_error)) = previous_measurement {
            ensure!(
                bytes > previous_bytes,
                "Higher target did not increase encoded size"
            );
            ensure!(
                squared_error < previous_error,
                "Higher target did not improve matched-frame luma"
            );
        }
        previous_measurement = Some((bytes, squared_error));
        println!(
            "pan target={bitrate} actual_bps={} frames={FRAMES} sampled=4 luma_rmse={:.2} luma_psnr_db={:.2}",
            bytes * 8 * 60 / FRAMES,
            mse.sqrt(),
            10.0 * (255.0_f64.powi(2) / mse).log10()
        );
    }
    Ok(())
}
