use super::{ShareQuality, Sharing, Source};
use crate::media::video::{EncodedVideoPacket, encoder_options::EncoderMode};
use anyhow::{Result, ensure};
use campfire_application::screen_share::ShareResolution;
use std::{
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
    crate::validate_ui_fixture_directory()?;
    let window = SourceWindow::start()?;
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
    let first_packet = EncodedVideoPacket::parse(first_packet)?;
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
