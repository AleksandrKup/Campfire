use super::*;
use std::{
    fs,
    io::Read,
    os::windows::process::CommandExt,
    path::PathBuf,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};
use windows::Win32::System::Threading::CREATE_NO_WINDOW;

mod shared_texture;
mod stream;
use shared_texture::{SharedTexture, SurfaceRole, hardware_device, read_luma, transfer};
use windows::Win32::Graphics::Direct3D11::ID3D11Device;

const WIDTH: u32 = 3840;
const HEIGHT: u32 = 2160;
const CHILD_RUN: &str = "CAMPFIRE_Q10_TEXTURE_RUN";
const TEST_NAME: &str =
    "media::video::codec::tests::isolated_process::isolated_codecs_exchange_4k_textures";

#[test]
#[ignore = "Two-process synthetic 4K D3D11 and hardware Media Foundation encode/decode"]
fn isolated_codecs_exchange_4k_textures() -> Result<()> {
    crate::validate_ui_fixture_directory()?;
    if let Some(run) = std::env::var_os(CHILD_RUN) {
        let id = run
            .to_str()
            .context("Invalid fixture id")?
            .parse::<u128>()?;
        let result = codec_child(id);
        if let Err(error) = &result {
            eprintln!("Isolated codec worker failed: {error:#}");
        }
        return result;
    }
    let device = hardware_device()?;
    let mut counts = Vec::new();
    for round in 0..14 {
        let luma = if round % 2 == 0 { 80 } else { 170 };
        let bytes = round_trip(&device, luma)?;
        let handles = super::process_handles()?;
        println!("Q10_ISOLATED_ROUND round={round} idr_bytes={bytes} handles={handles}");
        counts.push(handles);
    }
    let baseline = counts[1];
    let peak = counts[2..].iter().copied().max().unwrap();
    ensure!(peak <= baseline + 32, "Parent handles {baseline} -> {peak}");
    Ok(())
}

fn round_trip(device: &ID3D11Device, luma: u8) -> Result<usize> {
    let id = rand::random::<u128>();
    let _source = SharedTexture::new(device, id, SurfaceRole::Input, luma)?;
    let output = SharedTexture::new(device, id, SurfaceRole::Output, 16)?;
    let receipt = PacketFile::new(id)?;
    let mut child = Command::new(std::env::current_exe()?)
        .args([
            "--exact",
            TEST_NAME,
            "--ignored",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(CHILD_RUN, id.to_string())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW.0)
        .spawn()?;
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                ensure!(
                    status.success(),
                    "Isolated codec worker exited with {status}"
                );
                break;
            }
            Ok(None) if started.elapsed() < Duration::from_secs(30) => {
                thread::sleep(Duration::from_millis(10))
            }
            result => {
                child.kill().context("Stop the isolated fixture worker")?;
                child.wait()?;
                result?;
                anyhow::bail!("Isolated codec worker timed out");
            }
        }
    }
    let mut bytes = Vec::new();
    fs::File::open(&receipt.0)?
        .take(2 * 1024 * 1024 + 1)
        .read_to_end(&mut bytes)?;
    ensure!(
        !bytes.is_empty(),
        "Worker did not return the encoded packet"
    );
    ensure!(bytes.len() <= 2 * 1024 * 1024, "Oversized fixture IDR");
    let packet = EncodedVideoPacket::parse(bytes.into())?;
    ensure!(packet.keyframe && packet.sequence == 0 && super::is_keyframe(&packet.payload));
    let config = moq_mux::codec::h264::config(&packet.payload)?;
    ensure!((config.coded_width, config.coded_height) == (Some(WIDTH), Some(HEIGHT)));
    let actual = read_luma(device, &output.texture)?;
    ensure!(
        actual.abs_diff(luma) < 12,
        "Decoded luma {actual}, expected {luma}"
    );
    Ok(packet.payload.len())
}

// Only the synthetic compressed keyframe goes to the slot profile. GPU surfaces
// travel via named DXGI resources. The parent removes the file on every exit path.
struct PacketFile(PathBuf);
impl PacketFile {
    fn path(id: u128) -> Result<PathBuf> {
        Ok(crate::storage::DataPaths::initialize()?
            .settings
            .join("Diagnostics")
            .join(format!("q10-idr-{id}.bin")))
    }
    fn new(id: u128) -> Result<Self> {
        let path = Self::path(id)?;
        fs::File::create_new(&path)?;
        Ok(Self(path))
    }
}
impl Drop for PacketFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn native_input_frame() -> Result<Frame> {
    // moq-video 0.1.23 exposes its native Texture by reference but has no
    // public constructor for importing an external ID3D11Texture2D. Obtain
    // an owned NV12 destination on its device, then copy the shared input on GPU.
    let size = Size::new(WIDTH, HEIGHT);
    let seed = I420::new(size, vec![128; I420::len(size)?])?;
    let mut seed = Frame::new(Surface::I420(seed), Timestamp::ZERO);
    let mut seed_encoder = VideoEncoder::new(WIDTH, HEIGHT, 60, 24_000_000)?;
    let seed_packets = encode_frames(&mut seed_encoder, &mut seed)?;
    drop(seed_encoder);
    decode_native_frame(&seed_packets)
}

fn codec_child(id: u128) -> Result<()> {
    let mut frame = native_input_frame()?;
    let Surface::Texture(input) = &frame.surface else {
        anyhow::bail!("Expected native input")
    };
    transfer(input, id, SurfaceRole::Input).context("Copy shared input on encoder device")?;
    let mut encoder = VideoEncoder::new(WIDTH, HEIGHT, 60, 24_000_000)?;
    ensure!(encoder.is_reusable(), "Expected Media Foundation encoder");
    let packets = encode_frames(&mut encoder, &mut frame)?;
    drop(encoder);
    let decoded = decode_native_frame(&packets)?;
    let Surface::Texture(output) = &decoded.surface else {
        anyhow::bail!("Expected native decoder output")
    };
    transfer(output, id, SurfaceRole::Output).context("Publish shared output on decoder device")?;
    fs::write(PacketFile::path(id)?, &packets[0])?;
    Ok(())
}
