use super::{ShareQuality, Sharing, Source};
use crate::media::video::{EncodedVideoPacket, encoder_options::EncoderMode};
use anyhow::{Result, ensure};
use campfire_application::screen_share::ShareResolution;
use std::{
    os::windows::io::{AsRawHandle, OwnedHandle},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::HWND,
        Graphics::Gdi::{BLACKNESS, GetDC, PatBlt, ReleaseDC, WHITENESS},
        UI::WindowsAndMessaging::*,
    },
    core::w,
};

const WIDTH: i32 = 3840;
const HEIGHT: i32 = 2160;
struct SourceWindow {
    id: usize,
    still: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    thread: Option<thread::JoinHandle<Result<()>>>,
}
impl SourceWindow {
    fn start() -> Result<Self> {
        let stop = Arc::new(AtomicBool::new(false));
        let stopping = stop.clone();
        let still = Arc::new(AtomicBool::new(false));
        let freeze = still.clone();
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
                        if freeze.load(Ordering::Acquire) {
                            thread::sleep(Duration::from_millis(6));
                            continue;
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
            still,
            stop,
            thread: Some(thread),
        })
    }

    fn close(&mut self) -> Result<()> {
        self.stop.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            thread
                .join()
                .map_err(|_| anyhow::anyhow!("Synthetic window thread panicked"))??;
        }
        Ok(())
    }

    fn interrupted(
        &mut self,
        sharing: &Sharing,
        worker: &OwnedHandle,
        label: &str,
        elapsed: Duration,
    ) -> anyhow::Error {
        // The sender is dropped as CaptureClient::run returns. Its caller then
        // reports the actual failure on a separate channel.
        let open = unsafe { IsWindow(Some(HWND(self.id as *mut _))) }.as_bool();
        let cause = sharing.errors.recv_timeout(Duration::from_secs(2));
        let source = self.close();
        let exit = worker_exit(worker).map(|code| format!("0x{code:08X}"));
        anyhow::anyhow!(
            "4K capture stopped during {label} after {elapsed:?}, window open: {open}, worker: {cause:?}, exit: {exit:?}, source: {source:?}"
        )
    }
}
impl Drop for SourceWindow {
    fn drop(&mut self) {
        let _ = self.close();
    }
}

pub fn repeated_local_previews_release_their_worker_after_success_and_cancellation() -> Result<()> {
    use campfire_application::capture_catalog::CaptureJob;
    use std::os::windows::io::FromRawHandle;
    use windows::Win32::{
        Foundation::{HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT},
        System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject},
    };

    campfire_networking::test_support::validate_ui_fixture_directory()?;
    let window = SourceWindow::start()?;
    for cancel in [false, true] {
        for cycle in 0..10 {
            let preview = super::preview::PreviewCapture::start(Source::Window(format!(
                "window:{}",
                window.id
            )))?;
            let started_by = Instant::now() + Duration::from_secs(5);
            let process_id = loop {
                if let Some(process_id) = preview.worker_id() {
                    break process_id;
                }
                ensure!(Instant::now() < started_by, "Preview worker did not start");
                thread::yield_now();
            };
            let process = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, process_id)? };
            let process = unsafe { OwnedHandle::from_raw_handle(process.0) };
            let handle = HANDLE(process.as_raw_handle());
            ensure!(
                unsafe { WaitForSingleObject(handle, 0) } == WAIT_TIMEOUT,
                "Expected an active preview worker before stopping it"
            );
            if !cancel {
                let ready_by = Instant::now() + Duration::from_secs(15);
                let frame = loop {
                    if let Some(frame) = preview.poll()? {
                        break frame;
                    }
                    ensure!(Instant::now() < ready_by, "Preview did not complete");
                    thread::sleep(Duration::from_millis(5));
                };
                ensure!(
                    frame.width == 640 && frame.height == 360,
                    "4K preview returned unexpected dimensions"
                );
                ensure!(frame.rgba.len() == 640 * 360 * 4);
                ensure!(
                    unsafe { WaitForSingleObject(handle, 0) } == WAIT_OBJECT_0,
                    "Preview published ready while its GPU process was still alive"
                );
            }
            let stopping = Instant::now();
            drop(preview);
            ensure!(
                stopping.elapsed() < Duration::from_secs(2),
                "Preview cancellation waited too long"
            );
            ensure!(
                unsafe { WaitForSingleObject(handle, 0) } == WAIT_OBJECT_0,
                "Preview left its GPU process alive after closing"
            );
            eprintln!(
                "Preview lifecycle: cancel={cancel}, cycle={}, worker {process_id} exited",
                cycle + 1
            );
        }
    }
    Ok(())
}

fn worker_exit(worker: &OwnedHandle) -> Result<u32> {
    use windows::Win32::{
        Foundation::{HANDLE, WAIT_OBJECT_0},
        System::Threading::{GetExitCodeProcess, WaitForSingleObject},
    };

    let handle = HANDLE(worker.as_raw_handle());
    ensure!(
        unsafe { WaitForSingleObject(handle, 1000) } == WAIT_OBJECT_0,
        "Capture worker did not exit"
    );
    let mut code = 0;
    unsafe { GetExitCodeProcess(handle, &mut code)? };
    Ok(code)
}

pub fn closing_a_shared_window_reports_the_source_end() -> Result<()> {
    campfire_networking::test_support::validate_ui_fixture_directory()?;
    let mut window = SourceWindow::start()?;
    let pressure = Arc::new(campfire_networking::video_wire::VideoSendPressure::default());
    let handle = HWND(window.id as *mut _);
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
        pressure.clone(),
        &Arc::default(),
    );
    let ready_by = Instant::now() + Duration::from_secs(15);
    while !pending.ready()? {
        ensure!(Instant::now() < ready_by, "Capture did not start");
        thread::sleep(Duration::from_millis(5));
    }
    let sharing = pending.activate();
    // A reply can arrive before a driver crashes during teardown. Retain the
    // worker's original process identity even after the client drops its job.
    let worker = sharing.process.as_ref().unwrap().worker_handle()?;
    let packet_by = Instant::now() + Duration::from_secs(5);
    let first_packet = loop {
        if let Ok(packet) = packets.try_recv() {
            break packet;
        }
        ensure!(Instant::now() < packet_by, "No packet from the open window");
        thread::sleep(Duration::from_millis(5));
    };
    let first_packet = EncodedVideoPacket::parse(first_packet.bytes)?;
    ensure!(
        (first_packet.width, first_packet.height) == (WIDTH as u32, HEIGHT as u32),
        "Expected a 4K packet from the open window"
    );
    thread::sleep(Duration::from_millis(200));
    window.still.store(true, Ordering::Release);
    thread::sleep(Duration::from_millis(350));
    ensure!(
        matches!(
            packets.try_recv(),
            Err(tokio::sync::mpsc::error::TryRecvError::Empty)
        ),
        "An idle stream continued encoding a moving 4K source"
    );
    let requested = Instant::now();
    pressure.set_audience(1, false);
    let resumed = loop {
        if let Ok(packet) = packets.try_recv() {
            break EncodedVideoPacket::parse(packet.bytes)?;
        }
        ensure!(
            requested.elapsed() < Duration::from_secs(4),
            "No 4K frame after a viewer joined"
        );
        thread::sleep(Duration::from_millis(5));
    };
    ensure!(resumed.keyframe && (resumed.width, resumed.height) == (WIDTH as u32, HEIGHT as u32));
    println!(
        "4K standby: 0 extra packets in 550 ms, first viewer got a keyframe on a still window after {:.2} ms",
        requested.elapsed().as_secs_f64() * 1000.
    );
    let mut previous = (resumed.session, resumed.sequence);
    for viewers in [2, 3] {
        let joined = Instant::now();
        pressure.set_audience(viewers, false);
        loop {
            if let Ok(packet) = packets.try_recv() {
                let frame = EncodedVideoPacket::parse(packet.bytes)?;
                if frame.keyframe && (frame.session, frame.sequence) != previous {
                    previous = (frame.session, frame.sequence);
                    break;
                }
            }
            ensure!(
                joined.elapsed() < Duration::from_secs(3),
                "No 4K keyframe for viewer {viewers}"
            );
            thread::sleep(Duration::from_millis(5));
        }
        println!(
            "Static 4K viewer {viewers} received its keyframe after {:.2} ms",
            joined.elapsed().as_secs_f64() * 1000.
        );
    }
    // The entire disconnect may fall between two worker feedback samples.
    pressure.set_audience(0, false);
    pressure.set_audience(1, false);
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        if let Ok(packet) = packets.try_recv() {
            let frame = EncodedVideoPacket::parse(packet.bytes)?;
            if frame.keyframe && (frame.session, frame.sequence) != previous {
                break;
            }
        }
        ensure!(
            Instant::now() < deadline,
            "No new keyframe for a returning viewer"
        );
        thread::sleep(Duration::from_millis(5));
    }
    // Keep the synthetic source moving while comparing the three demand states.
    // The local decoder is tested separately. Count packets leaving the encoder.
    window.still.store(false, Ordering::Release);
    let mut count_packets = |label: &str| -> Result<u32> {
        let started_at = std::time::SystemTime::now();
        let start = Instant::now();
        let warmup = Duration::from_millis(500);
        let mut count = 0;
        while start.elapsed() < warmup + Duration::from_secs(1) {
            match packets.try_recv() {
                Ok(packet) => {
                    let frame = EncodedVideoPacket::parse(packet.bytes)?;
                    ensure!((frame.width, frame.height) == (WIDTH as u32, HEIGHT as u32));
                    if start.elapsed() >= warmup {
                        count += 1;
                    }
                }
                Err(tokio::sync::mpsc::error::TryRecvError::Empty) => {
                    thread::sleep(Duration::from_millis(3));
                }
                Err(tokio::sync::mpsc::error::TryRecvError::Disconnected) => {
                    return Err(window.interrupted(&sharing, &worker, label, start.elapsed()));
                }
            }
        }
        // Correlate this synthetic source with the test process's GPU engine
        // counters without adding timing or device queries to normal capture.
        println!(
            "CAMPFIRE_ENCODER_SAMPLE {}",
            serde_json::json!({
                "label": label,
                "start_ms": (started_at + warmup).duration_since(std::time::UNIX_EPOCH)?.as_millis(),
                "duration_ms": start.elapsed().saturating_sub(warmup).as_millis(),
                "packets": count,
            })
        );
        Ok(count)
    };
    pressure.set_local_preview(true);
    pressure.set_audience(0, false);
    let preview = count_packets("local preview")?;
    pressure.set_local_preview(false);
    let hidden = count_packets("hidden local preview")?;
    pressure.set_audience(1, false);
    let remote = count_packets("remote viewer")?;
    println!(
        "4K moving source, packets in 1 s: local {preview}, hidden {hidden}, hidden with viewer {remote}"
    );
    ensure!(preview > 0 && hidden == 0 && remote > 0);
    pressure.set_audience(0, false);
    window.close()?;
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
    let exit = worker_exit(&worker)?;
    // The test runner returns 101 when the fixture worker reports a closed
    // source. Neither a native exception nor an unrelated IPC error is success.
    ensure!(
        matches!(exit, 0 | 101)
            && matches!(cause.cause, super::CaptureFailure::Source)
            && (cause.detail.contains("Окно источника трансляции закрыто")
                || cause.detail.contains("closed")),
        "Unexpected end of capture, worker exit 0x{exit:08X}, cause: {cause:?}"
    );
    println!(
        "Closed fixture window ended capture after {:.3} ms, packets after close: {packets_after_close}, worker: {cause}, exit: 0x{exit:08X}",
        closed_at.elapsed().as_secs_f64() * 1000.0
    );
    Ok(())
}

pub fn automatic_capture_switches_hevc_h264_without_restarting_source() -> Result<()> {
    // Replace and stop the encoder both at a forced IDR and with GPU work in flight.
    for extra_frames in [0, 5] {
        switch_and_stop_automatic_capture(extra_frames)?;
    }
    Ok(())
}

fn switch_and_stop_automatic_capture(extra_frames: usize) -> Result<()> {
    use campfire_networking::video_wire::{VideoCodec, VideoSendPressure};
    campfire_networking::test_support::validate_ui_fixture_directory()?;
    let window = SourceWindow::start()?;
    let pressure = Arc::new(VideoSendPressure::default());
    pressure.set_audience(1, true);
    let (sender, mut packets) = tokio::sync::mpsc::channel(8);
    let mut pending = Sharing::prepare(
        Source::Window(format!("window:{}", window.id)),
        sender,
        ShareQuality {
            encoder: EncoderMode::Automatic,
            resolution: ShareResolution::Original,
            frames_per_second: 60,
            minimum_bitrate_mbps: 0,
            bitrate_limit_mbps: Some(40),
        },
        pressure.clone(),
        &Arc::default(),
    );
    let deadline = Instant::now() + Duration::from_secs(15);
    while !pending.ready()? {
        ensure!(Instant::now() < deadline, "Automatic capture did not start");
        thread::sleep(Duration::from_millis(5));
    }
    let sharing = pending.activate();
    let worker = sharing.process.as_ref().unwrap().worker_handle()?;
    let mut previous_session = None;
    for (compatible, codec) in [
        (true, VideoCodec::H265),
        (false, VideoCodec::H264),
        (true, VideoCodec::H265),
    ] {
        let mut current_session = None;
        let mut remaining = extra_frames;
        pressure.set_audience(1, compatible);
        let deadline = Instant::now() + Duration::from_secs(8);
        loop {
            if let Ok(error) = sharing.errors.try_recv() {
                anyhow::bail!("Automatic capture failed: {error}");
            }
            if let Ok(frame) = packets.try_recv() {
                let packet = EncodedVideoPacket::parse(frame.bytes)?;
                ensure!((packet.width, packet.height) == (WIDTH as u32, HEIGHT as u32));
                if current_session.is_none()
                    && packet.codec == codec
                    && packet.keyframe
                    && previous_session != Some(packet.session)
                {
                    current_session = Some(packet.session);
                } else if current_session == Some(packet.session) {
                    ensure!(packet.codec == codec);
                    remaining -= 1;
                }
                if current_session.is_some() && remaining == 0 {
                    previous_session = current_session;
                    println!("Automatic 4K capture: {codec:?}, keyframe + {extra_frames} frames");
                    break;
                }
            }
            ensure!(
                Instant::now() < deadline,
                "Automatic capture did not switch to {codec:?}"
            );
            thread::sleep(Duration::from_millis(5));
        }
    }
    drop(sharing);
    let exit = worker_exit(&worker)?;
    ensure!(
        exit == 0,
        "Automatic capture worker exited with 0x{exit:08X} after stop (+{extra_frames} frames)"
    );
    println!("Automatic 4K stop +{extra_frames} frames, exit: 0x{exit:08X}");
    drop(window);
    Ok(())
}
