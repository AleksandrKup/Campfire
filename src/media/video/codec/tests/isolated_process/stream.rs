use super::shared_texture::{copy_locked, nv12_texture, open_shared, sample_luma, staging_texture};
use super::*;
use std::{io::Write, process::Child};
use windows::Win32::Graphics::Direct3D11::ID3D11Texture2D;

const FRAMES: usize = 180;
const WARMUP: usize = 12;
const LEVELS: [u8; 4] = [48, 104, 160, 216];
const SAMPLE_POINTS: [(u32, u32); 5] = [
    (31, 31),
    (181, 777),
    (1551, 1050),
    (2500, 2017),
    (3801, 2131),
];

fn pattern_luma(phase: usize, x: u32, y: u32) -> u8 {
    LEVELS[(phase + (x / 128 + 3 * (y / 96)) as usize) % LEVELS.len()]
}

fn pattern_texture(device: &ID3D11Device, phase: usize) -> Result<ID3D11Texture2D> {
    let plane = (WIDTH * HEIGHT) as usize;
    let mut pixels = vec![128; plane + plane / 2];
    for (y, row) in pixels[..plane].chunks_mut(WIDTH as usize).enumerate() {
        for (column, tile) in row.chunks_mut(128).enumerate() {
            tile.fill(pattern_luma(phase, (column * 128) as u32, y as u32));
        }
    }
    nv12_texture(device, &pixels, 0)
}

const RUN: &str = "CAMPFIRE_Q10_STREAM_RUN";
const EXPECT_IDLE: &str = "CAMPFIRE_Q10_STREAM_IDLE";
const NAME: &str = "media::video::codec::tests::isolated_process::stream::continuous_shared_textures_survive_worker_exit";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stop {
    Requested,
    Terminated,
    Idle,
}

// Own only children launched by this fixture. Every error path reaps the worker.
struct Worker(Child);
impl Drop for Worker {
    fn drop(&mut self) {
        if !matches!(self.0.try_wait(), Ok(Some(_))) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

#[test]
#[ignore = "Continuous synthetic 4K NV12 across processes, including forced exit and real idle expiry"]
fn continuous_shared_textures_survive_worker_exit() -> Result<()> {
    if let Some(run) = std::env::var_os(RUN) {
        crate::validate_ui_fixture_directory()?;
        let id = run.to_str().context("Invalid stream fixture id")?.parse()?;
        let result = run_codec(id, std::env::var_os(EXPECT_IDLE).is_some());
        if let Err(error) = &result {
            eprintln!("Stream worker: {error:#}");
        }
        return result;
    }
    let mut stops = [Stop::Requested; 14];
    stops[4] = Stop::Terminated;
    stops[9] = Stop::Idle;
    verify_sessions(&stops)
}

#[test]
#[ignore = "Ten real idle expiries in one parent, followed by another complete 4K session"]
fn repeated_stream_worker_idle_expiry_bounds_parent_handles() -> Result<()> {
    let mut stops = [Stop::Requested; 13];
    stops[2..12].fill(Stop::Idle);
    verify_sessions(&stops)
}

fn verify_sessions(stops: &[Stop]) -> Result<()> {
    crate::validate_ui_fixture_directory()?;
    // The input and output threads each own their immediate D3D11 context.
    let input_device = hardware_device()?;
    let output_device = hardware_device()?;
    let mut counts = Vec::new();
    for (round, &stop) in stops.iter().enumerate() {
        let verified = if stop == Stop::Terminated {
            FRAMES / 2
        } else {
            FRAMES
        };
        let fps = session(&input_device, &output_device, stop, verified)?;
        let handles = super::super::process_handles()?;
        println!(
            "Q10_STREAM round={round} stop={stop:?} verified={verified} measured_fps={fps:.2} parent_handles={handles}"
        );
        counts.push(handles);
    }
    let baseline = counts[1];
    let peak = *counts[2..].iter().max().unwrap();
    ensure!(peak <= baseline + 32, "Parent handles {baseline} -> {peak}");
    Ok(())
}

fn session(
    input_device: &ID3D11Device,
    output_device: &ID3D11Device,
    stop: Stop,
    verified: usize,
) -> Result<f64> {
    let id = rand::random::<u128>();
    let input = SharedTexture::new(input_device, id, SurfaceRole::Input, 16)?;
    let output = SharedTexture::new(output_device, id, SurfaceRole::Output, 16)?;
    let patterns: Vec<_> = (0..LEVELS.len())
        .map(|phase| pattern_texture(input_device, phase))
        .collect::<Result<_>>()?;
    let staging = staging_texture(output_device, &output.texture)?;
    let output_context = unsafe { output_device.GetImmediateContext()? };

    let mut command = Command::new(std::env::current_exe()?);
    command
        .args([
            "--exact",
            NAME,
            "--ignored",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(RUN, id.to_string())
        .env_remove(EXPECT_IDLE)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW.0);
    if stop == Stop::Idle {
        command.env(EXPECT_IDLE, "1");
    }
    let mut worker = Worker(command.spawn()?);
    let stopping = std::sync::atomic::AtomicBool::new(false);
    let measured = thread::scope(|scope| -> Result<Duration> {
        let feed = scope.spawn(|| -> Result<()> {
            let context = unsafe { input_device.GetImmediateContext()? };
            for index in 0..FRAMES {
                if stopping.load(Ordering::Acquire) {
                    break;
                }
                let copy = copy_locked(
                    &context,
                    &input.texture,
                    &input.texture,
                    &patterns[index % patterns.len()],
                    0,
                    1,
                )
                .with_context(|| format!("Publish input {index}"));
                if stopping.load(Ordering::Acquire) {
                    break;
                }
                copy?;
            }
            Ok(())
        });
        let mut started = Instant::now();
        for index in 0..verified {
            if index == WARMUP {
                started = Instant::now();
            }
            let samples = sample_luma(&output_context, &output.texture, &staging, SAMPLE_POINTS)
                .with_context(|| format!("Read output {index}"))?;
            for ((x, y), actual) in SAMPLE_POINTS.into_iter().zip(samples) {
                let expected = pattern_luma(index, x, y);
                ensure!(
                    actual.abs_diff(expected) < 12,
                    "Frame {index} at ({x}, {y}): luma {actual}, expected {expected}"
                );
            }
        }
        let elapsed = started.elapsed();
        if stop == Stop::Terminated {
            stopping.store(true, Ordering::Release);
            ensure!(
                worker.0.try_wait()?.is_none(),
                "Worker exited before interruption"
            );
            worker.0.kill()?;
            ensure!(!worker.0.wait()?.success(), "Expected forced termination");
        }
        feed.join()
            .map_err(|_| anyhow::anyhow!("Input producer panicked"))??;
        Ok(elapsed)
    })?;
    if stop != Stop::Terminated {
        ensure!(
            worker.0.try_wait()?.is_none(),
            "Worker exited before its lifecycle check"
        );
        if stop == Stop::Requested {
            worker
                .0
                .stdin
                .take()
                .context("Missing control pipe")?
                .write_all(b"S")?;
        }
        let deadline = Instant::now()
            + if stop == Stop::Idle {
                crate::media::codec_workers::CODEC_IDLE_TIMEOUT + Duration::from_secs(10)
            } else {
                Duration::from_secs(10)
            };
        loop {
            if let Some(status) = worker.0.try_wait()? {
                ensure!(status.success(), "Stream worker exited with {status}");
                break;
            }
            ensure!(
                Instant::now() < deadline,
                "Worker did not exit after {stop:?}"
            );
            thread::sleep(Duration::from_millis(10));
        }
    }
    Ok((verified - WARMUP) as f64 / measured.as_secs_f64())
}

fn run_codec(id: u128, expect_idle: bool) -> Result<()> {
    let mut frame = native_input_frame()?;
    let Surface::Texture(input) = &frame.surface else {
        anyhow::bail!("Native input required")
    };
    let shared = open_shared(input, id, SurfaceRole::Input)?;
    let context = unsafe { input.device().GetImmediateContext()? };
    let mut encoder = VideoEncoder::new(WIDTH, HEIGHT, 60, 24_000_000)?;
    ensure!(encoder.is_reusable(), "Expected Media Foundation");
    let mut decoder = VideoDecoder::new();
    let mut shared_output: Option<ID3D11Texture2D> = None;
    let mut packets_seen = 0;
    let mut frames_seen = 0;
    let mut publish = |packets: Vec<Bytes>| -> Result<()> {
        for bytes in packets {
            let packet = EncodedVideoPacket::parse(bytes.clone())?;
            ensure!(
                packet.sequence == packets_seen && (packet.width, packet.height) == (WIDTH, HEIGHT)
            );
            ensure!(packets_seen > 0 || packet.keyframe);
            packets_seen += 1;
            for decoded in decoder.decode(bytes)? {
                let crate::media::video::Picture::Local(Surface::Texture(output)) =
                    &decoded.surface
                else {
                    anyhow::bail!("Native output required")
                };
                let shared = match &shared_output {
                    Some(shared) => shared,
                    None => shared_output.insert(open_shared(output, id, SurfaceRole::Output)?),
                };
                let context = unsafe { output.device().GetImmediateContext()? };
                copy_locked(&context, shared, shared, output.texture(), 0, 1)?;
                frames_seen += 1;
            }
        }
        Ok(())
    };
    for index in 0..FRAMES {
        copy_locked(&context, &shared, input.texture(), &shared, 1, 0)?;
        frame.timestamp = Timestamp::from_micros(index as u64 * 1_000_000 / 60)?;
        publish(encoder.encode(&frame)?)?;
    }
    publish(encoder.drain_packets()?)?;
    ensure!(
        packets_seen == FRAMES as u64 && frames_seen == FRAMES,
        "Stream length mismatch"
    );

    // Keep both codecs alive until a real stop or the production idle interval.
    let (sender, commands) = mpsc::sync_channel(1);
    thread::spawn(move || {
        let mut byte = [0];
        let command = std::io::stdin().read_exact(&mut byte).map(|()| byte[0]);
        let _ = sender.send(command);
    });
    match commands.recv_timeout(crate::media::codec_workers::CODEC_IDLE_TIMEOUT) {
        Ok(Ok(b'S')) if !expect_idle => Ok(()),
        Err(mpsc::RecvTimeoutError::Timeout) if expect_idle => Ok(()),
        _ => anyhow::bail!("Unexpected end of stream control"),
    }
}
