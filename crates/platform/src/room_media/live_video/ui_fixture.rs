//! Moving source pixels for the isolated stream-menu fixture; no capture devices.
use super::{LiveFrames, RasterFrame};
use anyhow::{Context, Result};
use std::{
    sync::mpsc,
    thread::JoinHandle,
    time::{Duration, Instant},
};

const WIDTH: u32 = 640;
const HEIGHT: u32 = 360;
const FRAMES_PER_SECOND: u64 = 30;
const FRAME_INTERVAL: Duration = Duration::from_nanos(1_000_000_000 / FRAMES_PER_SECOND);

/// Keeps the fixture source alive only while its desktop window exists.
pub struct UiFixtureVideo {
    stop: mpsc::SyncSender<()>,
    worker: Option<JoinHandle<()>>,
    #[cfg(windows)]
    decoder: campfire_media::test_support::Control,
}

impl LiveFrames {
    /// Windows defaults to real decoder textures. Set CAMPFIRE_UI_FIXTURE_VIDEO=raster
    /// to exercise CPU frames; Linux uses raster unless explicitly overridden.
    pub fn start_ui_fixture(&self, peer: &str) -> Result<UiFixtureVideo> {
        let mode = match std::env::var("CAMPFIRE_UI_FIXTURE_VIDEO") {
            Ok(mode) => mode,
            Err(std::env::VarError::NotPresent) => {
                if cfg!(windows) { "native" } else { "raster" }.to_owned()
            }
            Err(error) => return Err(error.into()),
        };
        anyhow::ensure!(
            mode == "raster" || (cfg!(windows) && mode == "native"),
            "Unsupported CAMPFIRE_UI_FIXTURE_VIDEO={mode}; use raster, or native on Windows"
        );
        let (stop, stopped) = mpsc::sync_channel(1);
        let (ready, readiness) = mpsc::sync_channel(1);
        let frames = self.clone();
        let peer = peer.to_owned();
        #[cfg(windows)]
        let decoder = campfire_media::test_support::Control::default();
        #[cfg(windows)]
        let decoder_worker = decoder.clone();
        let worker = std::thread::Builder::new()
            .name("campfire-fixture-video".into())
            .spawn(move || {
                let mut ready = Some(ready);
                #[cfg(windows)]
                let result = if mode == "native" {
                    native(&frames, &peer, &stopped, &mut ready, &decoder_worker)
                } else {
                    raster(&frames, &peer, &stopped, &mut ready)
                };
                #[cfg(not(windows))]
                let result = raster(&frames, &peer, &stopped, &mut ready);
                if let Err(error) = result
                    && matches!(stopped.try_recv(), Err(mpsc::TryRecvError::Empty))
                {
                    if let Some(ready) = ready.take() {
                        let _ = ready.send(Err(error));
                    } else {
                        eprintln!("UI fixture video: {error:#}");
                    }
                }
                frames.remove(&peer);
            })?;
        let fixture = UiFixtureVideo {
            stop,
            worker: Some(worker),
            #[cfg(windows)]
            decoder,
        };
        readiness
            .recv_timeout(Duration::from_secs(15))
            .context("Timed out waiting for the first synthetic video frame")??;
        Ok(fixture)
    }
}

impl Drop for UiFixtureVideo {
    fn drop(&mut self) {
        let _ = self.stop.try_send(());
        #[cfg(windows)]
        self.decoder.stop();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

type Readiness = Option<mpsc::SyncSender<Result<()>>>;

fn mark_ready(ready: &mut Readiness) {
    if let Some(ready) = ready.take() {
        let _ = ready.send(Ok(()));
    }
}

fn next_frame(stopped: &mpsc::Receiver<()>, started: Instant) -> bool {
    matches!(
        stopped.recv_timeout(FRAME_INTERVAL.saturating_sub(started.elapsed())),
        Err(mpsc::RecvTimeoutError::Timeout)
    )
}

fn raster(
    frames: &LiveFrames,
    peer: &str,
    stopped: &mpsc::Receiver<()>,
    ready: &mut Readiness,
) -> Result<()> {
    let slot = frames
        .0
        .streams
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .entry(peer.to_owned())
        .or_default()
        .clone();
    for frame_number in 1.. {
        let started = Instant::now();
        let mut pixels = Vec::with_capacity((WIDTH * HEIGHT * 4) as usize);
        for row in 0..HEIGHT {
            for column in 0..WIDTH {
                pixels.extend_from_slice(&if bright(column, row, frame_number) {
                    [245, 180, 70, 255]
                } else {
                    [25, 70, 130, 255]
                });
            }
        }
        slot.lock()
            .unwrap_or_else(|error| error.into_inner())
            .raster_ready(
                RasterFrame {
                    id: frame_number,
                    pixels: pixels.into(),
                    width: WIDTH,
                    height: HEIGHT,
                },
                &frames.0.paints,
            );
        mark_ready(ready);
        if !next_frame(stopped, started) {
            break;
        }
    }
    Ok(())
}

fn bright(column: u32, row: u32, frame_number: u64) -> bool {
    let offset = ((frame_number * 5) % u64::from(WIDTH)) as u32;
    ((column + WIDTH - offset) % WIDTH) < 70 || (column / 80 + row / 60).is_multiple_of(2)
}

#[cfg(windows)]
fn native(
    frames: &LiveFrames,
    peer: &str,
    stopped: &mpsc::Receiver<()>,
    ready: &mut Readiness,
    control: &campfire_media::test_support::Control,
) -> Result<()> {
    use campfire_media::test_support::{PresentationDevices, RemoteDecoder, VideoEncoder};
    use moq_video::{I420, Size, Surface};
    use std::sync::Arc;

    let size = Size::new(WIDTH, HEIGHT);
    let mut encoder = VideoEncoder::new(WIDTH, HEIGHT, FRAMES_PER_SECOND as u32, 2_000_000)?;
    let mut decoder = RemoteDecoder::start(control, Arc::new(PresentationDevices::default()))?;
    for frame_number in 1.. {
        let started = Instant::now();
        let mut pixels = vec![128; I420::len(size)?];
        for row in 0..HEIGHT {
            for column in 0..WIDTH {
                pixels[(row * WIDTH + column) as usize] = if bright(column, row, frame_number) {
                    200
                } else {
                    50
                };
            }
        }
        let frame = moq_video::Frame::new(
            Surface::I420(I420::new(size, pixels)?),
            moq_net::Timestamp::from_micros(frame_number * 1_000_000 / FRAMES_PER_SECOND)?,
        );
        for packet in encoder.encode(&frame)? {
            if let Some(decoded) = decoder.decode(&packet, false)?.frame {
                if ready.is_some() {
                    anyhow::ensure!(
                        decoded.surface().native().is_some(),
                        "Synthetic video decoder did not produce a native texture"
                    );
                }
                frames.publish(peer, decoded);
                mark_ready(ready);
            }
        }
        if !next_frame(stopped, started) {
            break;
        }
    }
    Ok(())
}
