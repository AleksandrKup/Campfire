//! Advance a DirectComposition swapchain without invalidating the Iced window.
//! Window layout and visual ownership stay on the GUI thread. The worker only
//! owns the converter and a reference to the swapchain, never the visual tree.
use super::{
    Frame, LiveFrames, Slot, StreamSlot,
    d3d11_video::{VideoProcessor, VideoTarget},
};
use anyhow::{Result, ensure};
use campfire_media::{NativePicture, video::DecodedVideoFrame};
use std::{
    sync::{
        Arc, Condvar, Mutex, Weak,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};
use windows::Win32::{
    Foundation::{HWND, RECT},
    Graphics::{
        Direct3D11::ID3D11Device,
        Dxgi::{DXGI_ERROR_WAS_STILL_DRAWING, DXGI_PRESENT_DO_NOT_WAIT, IDXGISwapChain1},
    },
    UI::WindowsAndMessaging::IsIconic,
};

/// A change can arrive while a picture is being converted, before we wait.
/// Remember the generation instead of queueing a wake per decoded picture.
#[derive(Default)]
pub(super) struct FrameClock {
    generation: Mutex<u64>,
    wake: Condvar,
}

impl FrameClock {
    pub(super) fn changed(&self) {
        let mut current = self
            .generation
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        *current = current.wrapping_add(1);
        self.wake.notify_all();
    }

    fn snapshot(&self) -> u64 {
        *self
            .generation
            .lock()
            .unwrap_or_else(|error| error.into_inner())
    }

    fn wait(&self, before: u64, deadline: Option<Instant>) {
        let current = self
            .generation
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if *current != before {
            return;
        }
        if let Some(deadline) = deadline {
            if let Some(delay) = deadline.checked_duration_since(Instant::now()) {
                drop(self.wake.wait_timeout(current, delay));
            }
        } else {
            drop(self.wake.wait(current));
        }
    }
}

struct Playback {
    running: AtomicBool,
    visible: Arc<AtomicBool>,
    last_frame: AtomicU64,
    clock: Arc<FrameClock>,
    cutouts: Mutex<Option<Arc<[RECT]>>>,
    slot: Weak<Mutex<Slot>>,
}

pub(super) struct Presenter {
    playback: Arc<Playback>,
    device: ID3D11Device,
    size: (u32, u32),
}

impl Presenter {
    pub(super) fn start(
        window: HWND,
        visible: Arc<AtomicBool>,
        frames: &LiveFrames,
        slot: &StreamSlot,
        source: &dyn NativePicture,
        chain: IDXGISwapChain1,
    ) -> Result<Self> {
        let converter = VideoProcessor::new(source)?;
        let target = converter.output(unsafe { chain.GetBuffer(0)? })?;
        let (clock, initial_frame) = {
            let latest = slot.lock().unwrap_or_else(|error| error.into_inner());
            (latest.clock.clone(), latest.last_native)
        };
        let playback = Arc::new(Playback {
            running: AtomicBool::new(true),
            visible,
            last_frame: AtomicU64::new(initial_frame),
            clock,
            cutouts: Mutex::new(None),
            slot: Arc::downgrade(slot),
        });
        let worker = playback.clone();
        let frames = frames.clone();
        let owner = window.0 as isize;
        std::thread::Builder::new()
            .name("campfire-video-present".into())
            .spawn(move || {
                let window = HWND(owner as _);
                worker.run(window, &frames, converter, target, chain);
                // A different resolution, software fallback or a replaced slot
                // needs one new window paint to bind the new picture.
                if worker.running.swap(false, Ordering::AcqRel) {
                    frames.0.paints.request();
                }
            })?;
        Ok(Self {
            playback,
            device: source.device().clone(),
            size: (source.width(), source.height()),
        })
    }

    pub(super) fn matches(
        &self,
        slot: &StreamSlot,
        source: &dyn NativePicture,
        frame_id: u64,
    ) -> bool {
        self.playback.slot.ptr_eq(&Arc::downgrade(slot))
            && self.device == *source.device()
            && self.size == (source.width(), source.height())
            // Retain the old plane until a software replacement is actually
            // drawn. A new picture on the same device can restart playback.
            && (self.running() || self.playback.last_frame.load(Ordering::Acquire) == frame_id)
    }

    // Only the most recent mask matters. Waking a paused stream refreshes
    // its last texture, without waiting for a new packet or touching Iced.
    pub(super) fn set_cutouts(&self, rectangles: Vec<RECT>) {
        let mut current = self
            .playback
            .cutouts
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if current.as_deref() == Some(rectangles.as_slice()) {
            return;
        }
        *current = Some(rectangles.into());
        drop(current);
        self.playback.clock.changed();
    }

    pub(super) fn running(&self) -> bool {
        self.playback.running.load(Ordering::Acquire)
    }
}

impl Drop for Presenter {
    fn drop(&mut self) {
        self.playback.running.store(false, Ordering::Release);
        self.playback.clock.changed();
    }
}

impl Playback {
    fn run(
        &self,
        window: HWND,
        frames: &LiveFrames,
        converter: VideoProcessor,
        target: VideoTarget,
        chain: IDXGISwapChain1,
    ) {
        let mut last_presented = None;
        let mut last_cutouts = None;
        loop {
            let revision = self.clock.snapshot();
            if !self.running.load(Ordering::Acquire) {
                return;
            }
            let cutouts = self
                .cutouts
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .clone();
            let Some(cutouts) = cutouts else {
                // Initial layout has not yet been submitted. Do not send an
                // unmasked frame over an open menu.
                self.clock.wait(revision, None);
                continue;
            };
            let Some(slot) = self.slot.upgrade() else {
                return;
            };
            let now = Instant::now();
            let (frame, playout, deadline) = {
                let mut latest = slot.lock().unwrap_or_else(|error| error.into_inner());
                let deadline = frames
                    .select_due(&slot, &mut latest, now)
                    .map(|delay| now + delay);
                let Some(Frame::Native(frame)) = &latest.visible else {
                    return;
                };
                let frame = frame.clone();
                latest.waiting_for_frame = false;
                (frame, latest.playout.clone(), deadline)
            };
            drop(slot);
            let Some(source) = frame.surface().native() else {
                return;
            };
            if !converter.matches(source) {
                return;
            }
            self.last_frame.store(frame.frame_id(), Ordering::Release);
            if !self.visible.load(Ordering::Acquire) {
                self.clock.wait(revision, deadline);
                continue;
            }
            if unsafe { IsIconic(window) }.as_bool() {
                self.clock
                    .wait(revision, Some(now + Duration::from_millis(150)));
                continue;
            }
            let new_picture = last_presented != Some(frame.frame_id());
            let mask_changed = last_cutouts
                .as_ref()
                .is_none_or(|previous| !Arc::ptr_eq(previous, &cutouts));
            if new_picture || mask_changed {
                if let Err(error) =
                    self.present(&frame, source, &converter, &target, &chain, &cutouts)
                {
                    if self.running.load(Ordering::Acquire) && frame.request_cpu_presentation() {
                        eprintln!("D3D11 frame presentation: {error:#}");
                    }
                    return;
                }
                if !self.running.load(Ordering::Acquire) {
                    return;
                }
                last_presented = Some(frame.frame_id());
                last_cutouts = Some(cutouts);
                if new_picture && let Some(playout) = playout {
                    playout.record_draw(frame.frame_id());
                }
            }
            self.clock.wait(revision, deadline);
        }
    }

    fn present(
        &self,
        frame: &DecodedVideoFrame,
        source: &dyn NativePicture,
        converter: &VideoProcessor,
        target: &VideoTarget,
        chain: &IDXGISwapChain1,
        cutouts: &[RECT],
    ) -> Result<()> {
        let color = frame
            .surface()
            .color()
            .unwrap_or_else(|| moq_video::Color::infer(frame.size()));
        // Keep both the decoder texture and its input view alive until completion.
        let _input = converter.submit(source, color, target, cutouts)?;
        let deadline = Instant::now() + Duration::from_secs(1);
        while !converter.wait_for_completion()? {
            ensure!(
                Instant::now() < deadline,
                "D3D11 video conversion timed out"
            );
        }
        while self.running.load(Ordering::Acquire) {
            let result = unsafe { chain.Present(0, DXGI_PRESENT_DO_NOT_WAIT) };
            if result != DXGI_ERROR_WAS_STILL_DRAWING {
                return Ok(result.ok()?);
            }
            ensure!(
                Instant::now() < deadline,
                "DXGI video presentation timed out"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
        Ok(())
    }
}
