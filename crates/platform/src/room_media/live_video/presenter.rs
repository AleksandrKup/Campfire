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
    cutouts: Mutex<Option<Arc<Mask>>>,
    #[cfg(feature = "test-support")]
    processed_revision: AtomicU64,
    #[cfg(feature = "test-support")]
    presented_frames: AtomicU64,
    slot: Weak<Mutex<Slot>>,
}

#[derive(PartialEq)]
enum Mask {
    Covered(RECT),
    Visible(Vec<RECT>),
}

impl Mask {
    fn new((width, height): (u32, u32), rectangles: Vec<RECT>) -> Self {
        // These are already clipped to the fitted video in source pixels.
        // Require a solid cover, not the bounding box of a rounded dialog.
        let full = RECT {
            left: 0,
            top: 0,
            right: width as i32,
            bottom: height as i32,
        };
        if rectangles.contains(&full) {
            Self::Covered(full)
        } else {
            Self::Visible(rectangles)
        }
    }

    fn needs_present(&self, previous: Option<&Self>, new_picture: bool) -> bool {
        // A rapid A → B → A can replace the Arc before the worker sees B.
        // Keep the common identical-Arc path cheap, and compare geometry only
        // when the UI actually submitted a different mask.
        previous.is_none_or(|old| !std::ptr::eq(old, self) && old != self)
            || (new_picture && matches!(self, Self::Visible(_)))
    }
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
            #[cfg(feature = "test-support")]
            processed_revision: AtomicU64::new(u64::MAX),
            #[cfg(feature = "test-support")]
            presented_frames: AtomicU64::new(0),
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
        let mask = Mask::new(self.size, rectangles);
        let mut current = self
            .playback
            .cutouts
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if current.as_deref() == Some(&mask) {
            return;
        }
        *current = Some(Arc::new(mask));
        drop(current);
        self.playback.clock.changed();
    }

    #[cfg(feature = "test-support")]
    pub(super) fn caught_up(&self) -> bool {
        self.playback.processed_revision.load(Ordering::Acquire) == self.playback.clock.snapshot()
    }

    #[cfg(feature = "test-support")]
    pub(super) fn presented_frames(&self) -> u64 {
        self.playback.presented_frames.load(Ordering::Acquire)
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
    fn finish_iteration(&self, revision: u64, deadline: Option<Instant>) {
        #[cfg(feature = "test-support")]
        self.processed_revision.store(revision, Ordering::Release);
        self.clock.wait(revision, deadline);
    }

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
            let new_picture = last_presented != Some(frame.frame_id());
            if !self.visible.load(Ordering::Acquire)
                || !cutouts.needs_present(last_cutouts.as_deref(), new_picture)
            {
                self.finish_iteration(revision, deadline);
                continue;
            }
            if unsafe { IsIconic(window) }.as_bool() {
                self.clock
                    .wait(revision, Some(now + Duration::from_millis(150)));
                continue;
            }
            if let Err(error) = self.present(&frame, source, &converter, &target, &chain, &cutouts)
            {
                if self.running.load(Ordering::Acquire) && frame.request_cpu_presentation() {
                    eprintln!("D3D11 frame presentation: {error:#}");
                }
                return;
            }
            if !self.running.load(Ordering::Acquire) {
                return;
            }
            if new_picture && matches!(*cutouts, Mask::Visible(_)) {
                last_presented = Some(frame.frame_id());
                // Count a successful Present once per picture, excluding mask-only redraws.
                #[cfg(feature = "test-support")]
                self.presented_frames.fetch_add(1, Ordering::Release);
                if let Some(playout) = playout {
                    playout.record_draw(frame.frame_id());
                }
            }
            last_cutouts = Some(cutouts);
            self.finish_iteration(revision, deadline);
        }
    }

    fn present(
        &self,
        frame: &DecodedVideoFrame,
        source: &dyn NativePicture,
        converter: &VideoProcessor,
        target: &VideoTarget,
        chain: &IDXGISwapChain1,
        cutouts: &Mask,
    ) -> Result<()> {
        // Keep both the decoder texture and its input view alive until completion.
        let _input = match cutouts {
            Mask::Covered(full) => {
                // Clear the old plane once, without first converting a hidden frame.
                converter.submit_mask(target, std::slice::from_ref(full))?;
                None
            }
            Mask::Visible(rectangles) => {
                let color = frame
                    .surface()
                    .color()
                    .unwrap_or_else(|| moq_video::Color::infer(frame.size()));
                Some(converter.submit(source, color, target, rectangles)?)
            }
        };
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn covered_tile_clears_once_and_repaints_even_on_a_paused_stream() {
        let size = (3840, 2160);
        let full = RECT {
            left: 0,
            top: 0,
            right: 3840,
            bottom: 2160,
        };
        let edge = RECT {
            right: 3839,
            ..full
        };
        let shown = Mask::new(size, vec![]);
        let partial = Mask::new(size, vec![edge]);
        let hidden = Mask::new(size, vec![edge, full]);

        assert!(hidden.needs_present(None, false));
        assert!(hidden.needs_present(Some(&partial), false));
        assert!(!hidden.needs_present(Some(&hidden), true));
        assert!(!hidden.needs_present(Some(&hidden), false));
        assert!(partial.needs_present(Some(&hidden), false));
        assert!(!partial.needs_present(Some(&partial), false));
        assert!(partial.needs_present(Some(&partial), true));
        let same_partial = Mask::new(size, vec![edge]);
        let same_hidden = Mask::new(size, vec![full]);
        assert!(!same_partial.needs_present(Some(&partial), false));
        assert!(same_partial.needs_present(Some(&partial), true));
        assert!(!same_hidden.needs_present(Some(&hidden), true));
        assert!(shown.needs_present(Some(&hidden), false));
        let larger_source = Mask::new((4096, 2160), vec![full]);
        assert!(larger_source.needs_present(Some(&larger_source), true));
    }
}
