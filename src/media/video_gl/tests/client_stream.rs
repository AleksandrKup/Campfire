use super::*;
use crate::media::{
    screen::{ShareQuality, ShareResolution, Sharing, Source},
    video::{Picture, Player, encoder_options::EncoderMode},
};
use std::sync::atomic::{AtomicBool, Ordering};
use windows::{
    Win32::{
        Graphics::Gdi::{BLACKNESS, GetDC, PatBlt, ReleaseDC, WHITENESS},
        UI::WindowsAndMessaging::*,
    },
    core::w,
};

const WIDTH: i32 = 3840;
const HEIGHT: i32 = 2160;
struct SourceWindow {
    id: usize,
    stop: Arc<AtomicBool>,
    thread: Option<thread::JoinHandle<Result<()>>>,
}
impl SourceWindow {
    fn start() -> Result<Self> {
        let stop = Arc::new(AtomicBool::new(false));
        let stopping = stop.clone();
        let (created, window) = mpsc::sync_channel(1);
        let thread = thread::spawn(move || -> Result<()> {
            let hwnd = unsafe {
                CreateWindowExW(
                    WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                    w!("STATIC"),
                    w!("Campfire · тестовый источник 4K"),
                    WS_POPUP,
                    0,
                    0,
                    WIDTH,
                    HEIGHT,
                    None,
                    None,
                    None,
                    None,
                )?
            };
            let result = (|| -> Result<()> {
                unsafe {
                    SetWindowPos(
                        hwnd,
                        Some(HWND_BOTTOM),
                        0,
                        0,
                        WIDTH,
                        HEIGHT,
                        SWP_NOACTIVATE | SWP_SHOWWINDOW,
                    )?;
                }
                created.send(hwnd.0 as usize)?;
                let mut tick = 0u32;
                while !stopping.load(Ordering::Acquire) {
                    let mut msg = MSG::default();
                    unsafe {
                        while PeekMessageW(&mut msg, Some(hwnd), 0, 0, PM_REMOVE).as_bool() {
                            let _ = TranslateMessage(&msg);
                            DispatchMessageW(&msg);
                        }
                        let dc = GetDC(Some(hwnd));
                        ensure!(!dc.is_invalid());
                        let white = (tick / 12).is_multiple_of(2);
                        let painted = PatBlt(
                            dc,
                            0,
                            0,
                            WIDTH,
                            HEIGHT,
                            if white { WHITENESS } else { BLACKNESS },
                        );
                        // A moving stripe generates fresh frames even on static-content capture.
                        let stripe = PatBlt(
                            dc,
                            ((tick % 90) * 32) as i32,
                            0,
                            32,
                            HEIGHT,
                            if white { BLACKNESS } else { WHITENESS },
                        );
                        ReleaseDC(Some(hwnd), dc);
                        painted.ok()?;
                        stripe.ok()?;
                    }
                    tick = tick.wrapping_add(1);
                    thread::sleep(Duration::from_millis(6));
                }
                Ok(())
            })();
            unsafe { DestroyWindow(hwnd)? };
            result
        });
        let id = window.recv_timeout(Duration::from_secs(5))?;
        Ok(Self {
            id,
            stop,
            thread: Some(thread),
        })
    }
}
impl Drop for SourceWindow {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[test]
#[ignore = "Requires Windows Graphics Capture and hardware encoding for a fixture-owned window"]
fn closing_a_shared_window_reports_the_source_end() -> Result<()> {
    run_capture_fixture(|_| verify_source_window_closure())
}

fn verify_source_window_closure() -> Result<()> {
    let window = SourceWindow::start()?;
    let handle = windows::Win32::Foundation::HWND(window.id as *mut _);
    let (packet_sender, mut packets) = tokio::sync::mpsc::channel(8);
    let mut pending = Sharing::prepare(
        Source::Window(format!("window:{}", window.id)),
        packet_sender,
        ShareQuality {
            encoder: EncoderMode::Hardware,
            resolution: ShareResolution::Original,
            frames_per_second: 60,
            minimum_bitrate_mbps: 40,
            bitrate_limit_mbps: Some(40),
        },
        Arc::default(),
        &Arc::default(),
    );
    let ready_by = Instant::now() + Duration::from_secs(15);
    while !pending.ready()? {
        ensure!(Instant::now() < ready_by, "Capture did not start");
        thread::sleep(Duration::from_millis(5));
    }
    let sharing = pending.activate();
    let packet_by = Instant::now() + Duration::from_secs(5);
    let first_packet = loop {
        if let Ok(packet) = packets.try_recv() {
            break packet;
        }
        ensure!(Instant::now() < packet_by, "No packet from the open window");
        thread::sleep(Duration::from_millis(5));
    };
    let first_packet = crate::media::video::EncodedVideoPacket::parse(first_packet)?;
    ensure!(
        (first_packet.width, first_packet.height) == (WIDTH as u32, HEIGHT as u32),
        "Expected a 4K packet from the open window"
    );
    drop(window);
    ensure!(
        !unsafe { IsWindow(Some(handle)) }.as_bool(),
        "The owned source window is still open"
    );
    let closed_at = Instant::now();
    let mut packets_after_close = 0;
    let cause = loop {
        if let Ok(error) = sharing.errors.try_recv() {
            break error;
        }
        while packets.try_recv().is_ok() {
            packets_after_close += 1;
        }
        ensure!(
            closed_at.elapsed() < Duration::from_secs(4),
            "Capture stayed active after closing the source, {packets_after_close} packets after close"
        );
        thread::sleep(Duration::from_millis(5));
    };
    println!(
        "Closed fixture window ended capture after {:.3} ms, packets after close: {packets_after_close}, worker: {cause}",
        closed_at.elapsed().as_secs_f64() * 1000.0
    );
    Ok(())
}

#[test]
#[ignore = "Live WGC of a fixture-owned window, hardware H.264 processes and D3D11/OpenGL presentation"]
fn capture_decode_and_present_a_private_4k_window() -> Result<()> {
    run_capture_fixture(sessions)
}

fn run_capture_fixture(check: fn(&glow::Context) -> Result<()>) -> Result<()> {
    crate::validate_ui_fixture_directory()?;
    let result = Arc::new(Mutex::new(None));
    let report = result.clone();
    let options = eframe::NativeOptions {
        persist_window: false,
        viewport: egui::ViewportBuilder::default()
            .with_visible(false)
            .with_inner_size([96., 96.]),
        event_loop_builder: Some(Box::new(|builder| {
            builder.with_any_thread(true);
        })),
        ..Default::default()
    };
    eframe::run_native(
        "Campfire · проверка видеопроцессов",
        options,
        Box::new(move |creation| {
            let checked = creation
                .gl
                .as_ref()
                .context("No OpenGL context")
                .and_then(|gl| check(gl));
            *report.lock().unwrap() = Some(checked);
            Ok(Box::new(super::HiddenFixture))
        }),
    )
    .map_err(|err| anyhow::anyhow!("{err}"))?;
    result
        .lock()
        .unwrap()
        .take()
        .context("The presentation test did not start")?
}
fn sessions(gl: &glow::Context) -> Result<()> {
    let root = crate::storage::DataPaths::initialize()?
        .settings
        .join("Diagnostics")
        .join(format!(
            "live-capture-{}",
            crate::networking::room::random_id()
        ));
    let (host, viewer) = crate::media::video::joined_video_room(
        root.join("Host/DataCampfire/Settings"),
        root.join("Viewer/DataCampfire/Settings"),
    )?;
    let tested = play_sessions(gl, &host, &viewer);
    let viewer_stopped = viewer.stop_and_wait();
    let host_stopped = host.stop_and_wait();
    drop((viewer, host));
    let parent = crate::storage::DataPaths::initialize()?
        .settings
        .join("Diagnostics")
        .canonicalize()?;
    let fixture = root.canonicalize()?;
    ensure!(
        fixture.parent() == Some(parent.as_path()),
        "Unexpected fixture directory"
    );
    std::fs::remove_dir_all(fixture)?;
    viewer_stopped?;
    host_stopped?;
    tested
}
fn play_sessions(
    gl: &glow::Context,
    host: &crate::networking::room::RoomHandle,
    viewer: &crate::networking::room::RoomHandle,
) -> Result<()> {
    use crate::process_resources::handle_types::HandleTypes;

    let window = SourceWindow::start()?;
    let encoders = Arc::default();
    let decoders = crate::media::video::PlayerWorkers::default();
    let mut handles = Vec::new();
    for round in 0..26 {
        while viewer.screen_events.try_recv().is_ok() {}
        let mut pending = Sharing::prepare(
            Source::Window(format!("window:{}", window.id)),
            host.screen.clone(),
            ShareQuality {
                encoder: EncoderMode::Hardware,
                resolution: ShareResolution::Original,
                frames_per_second: 60,
                minimum_bitrate_mbps: 12,
                bitrate_limit_mbps: (round % 2 == 0).then_some(24),
            },
            host.video_send_pressure.clone(),
            &encoders,
        );
        let deadline = Instant::now() + Duration::from_secs(15);
        while !pending.ready()? {
            ensure!(Instant::now() < deadline, "Capture did not become ready");
            thread::sleep(Duration::from_millis(5));
        }
        if round == 0 {
            ensure!(
                viewer.screen_events.try_recv().is_err(),
                "Capture escaped activation gate"
            );
        }
        if round == 2 {
            drop(pending);
            continue;
        }
        let sharing = pending.activate();
        let player = Player::with_workers(&decoders);
        if round == 8 {
            player.submit(verify_requested_keyframe(host, viewer)?);
        }
        let mut renderer = Resources::new(gl).map_err(anyhow::Error::msg)?;
        let read = (|| -> Result<_> {
            let mut presented = 0;
            let mut light = false;
            let mut dark = false;
            let mut first = None;
            let mut first_counts = (0, 0);
            let mut saw_cpu = false;
            let mut worker_errors = 0;
            let mut received = 0;
            let mut latest = None;
            let mut last_presented = None;
            let mut pending = false;
            let deadline = Instant::now() + Duration::from_secs(12);
            while presented < 150 && Instant::now() < deadline {
                if let Ok(err) = sharing.errors.try_recv() {
                    anyhow::bail!("capture: {err}")
                }
                if let Ok(err) = player.errors.try_recv() {
                    worker_errors += 1;
                    ensure!(round == 4 && worker_errors == 1, "player: {err}");
                }
                while let Ok((_, bytes)) = viewer.screen_events.try_recv() {
                    received += 1;
                    player.submit(bytes)
                }
                let decoded = player.take_latest();
                let should_paint = decoded.is_some() || pending;
                if let Some(decoded) = decoded {
                    latest = Some(decoded);
                }
                if should_paint && let Some(frame) = &latest {
                    ensure!(
                        frame.size() == Size::new(WIDTH as u32, HEIGHT as u32),
                        "Actual capture size {:?}",
                        frame.size()
                    );
                    let native = matches!(frame.surface, Picture::Imported(..));
                    if !native {
                        ensure!(
                            round == 6
                                && presented > 95
                                && matches!(frame.surface, Picture::Local(Surface::I420(_))),
                            "Expected imported NV12"
                        );
                        saw_cpu = true;
                    }
                    unsafe {
                        gl.disable(glow::SCISSOR_TEST);
                        gl.viewport(0, 0, 32, 32);
                    }
                    let painted = renderer.paint(gl, frame);
                    pending = painted.pending;
                    let Some(painted_id) =
                        painted.frame_id.filter(|id| Some(*id) != last_presented)
                    else {
                        thread::sleep(Duration::from_millis(1));
                        continue;
                    };
                    last_presented = Some(painted_id);
                    ensure!(
                        !native
                            || renderer
                                .native
                                .as_ref()
                                .is_some_and(|native| native.presents(painted_id)),
                        "No GPU presentation"
                    );
                    let pixel = super::read_pixel(gl, 16, 16);
                    light |= pixel[0] > 190;
                    dark |= pixel[0] < 60;
                    presented += 1;
                    if round == 4 && presented == 60 {
                        player.interrupt_decoder_fixture();
                    }
                    if round == 6 && presented == 96 {
                        frame.request_cpu_presentation();
                    }
                    if presented == 30 {
                        first = Some(Instant::now());
                        first_counts = (
                            sharing.stats.frames.load(Ordering::Relaxed),
                            player.stats.frames.load(Ordering::Relaxed),
                        );
                    }
                } else {
                    thread::sleep(Duration::from_millis(1));
                }
            }
            ensure!(
                presented == 150 && light && dark,
                "Round {round}: rendered {presented} frames light={light} dark={dark}, sent {}, received {received}, decoded {}, queue drops {}, late drops {}, keyframe skips {}, presentation drops {}",
                sharing.stats.frames.load(Ordering::Relaxed),
                player.stats.frames.load(Ordering::Relaxed),
                player.stats.queue_skipped.load(Ordering::Relaxed),
                player.stats.late_skipped.load(Ordering::Relaxed),
                player.stats.keyframe_skipped.load(Ordering::Relaxed),
                player.stats.presentation_skipped.load(Ordering::Relaxed),
            );
            ensure!(round != 4 || worker_errors == 1, "Missing worker failure");
            ensure!(round != 6 || saw_cpu, "Missing CPU presentation fallback");
            let seconds = first.context("No first frame")?.elapsed().as_secs_f64();
            let sent =
                (sharing.stats.frames.load(Ordering::Relaxed) - first_counts.0) as f64 / seconds;
            let decoded =
                (player.stats.frames.load(Ordering::Relaxed) - first_counts.1) as f64 / seconds;
            Ok(((presented - 30) as f64 / seconds, sent, decoded))
        })();
        renderer.destroy(gl);
        drop(player);
        drop(sharing);
        let (fps, sent, decoded) = read?;
        let mut count = 0;
        unsafe {
            windows::Win32::System::Threading::GetProcessHandleCount(
                windows::Win32::System::Threading::GetCurrentProcess(),
                &mut count,
            )?;
        }
        handles.push(count);
        let handle_types = HandleTypes::read()?;
        eprintln!(
            "CLIENT_CODEC round={round} rendered=150 sent_fps={sent:.2} decoded_fps={decoded:.2} displayed_fps={fps:.2} handles={count} {handle_types:?}"
        );
    }
    ensure!(
        handles[2..].iter().copied().max().unwrap() <= handles[1] + 32,
        "Parent handle series {handles:?}"
    );
    Ok(())
}

fn verify_requested_keyframe(
    host: &crate::networking::room::RoomHandle,
    viewer: &crate::networking::room::RoomHandle,
) -> Result<bytes::Bytes> {
    use crate::media::video::{EncodedVideoPacket, PlayerInput};

    let baseline = host.video_send_pressure.feedback().keyframe_request;
    let (peer, first) = viewer.screen_events.recv_timeout(Duration::from_secs(3))?;
    let anchor = EncodedVideoPacket::parse(first.clone())?;
    ensure!(anchor.keyframe);
    let paused = PlayerInput::without_decoder_for_fixture();
    ensure!(!paused.submit(first));
    viewer.screen_delivery.watch(&peer, Arc::downgrade(&paused));
    let result = (|| -> Result<_> {
        let deadline = Instant::now() + Duration::from_secs(3);
        // Leave the queue undrained so it loses the tail of this GOP.
        while host.video_send_pressure.feedback().keyframe_request == baseline {
            ensure!(
                Instant::now() < deadline,
                "The publisher received no keyframe request"
            );
            thread::sleep(Duration::from_millis(1));
        }
        let requested_at = Instant::now();
        while Instant::now() < deadline {
            if let Some(bytes) = paused.receive_for_fixture(Duration::from_millis(20)) {
                let packet = EncodedVideoPacket::parse(bytes.clone())?;
                if packet.keyframe && packet.sequence > anchor.sequence {
                    ensure!(
                        packet.sequence < anchor.sequence + 30,
                        "Received periodic keyframe {}, not an early one after {}",
                        packet.sequence,
                        anchor.sequence
                    );
                    eprintln!(
                        "CLIENT_KEYFRAME anchor={} requested_idr={} response_ms={:.0}",
                        anchor.sequence,
                        packet.sequence,
                        requested_at.elapsed().as_secs_f64() * 1000.0
                    );
                    return Ok(bytes);
                }
            }
        }
        anyhow::bail!("The capture worker did not produce a keyframe")
    })();
    viewer.screen_delivery.unwatch(&peer);
    result
}
