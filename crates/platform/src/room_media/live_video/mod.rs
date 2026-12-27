//! Latest-frame delivery. Raster conversion runs outside the room controller and GUI.
use campfire_application::{
    live_video::{RasterFrame, VideoSource},
    playback::DecoderFactory,
    session::{EventSignal, NextEvent},
};
use campfire_media::video::{DecodedVideoFrame, Player, PlayerWorkers};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, OnceLock, Weak, mpsc},
    time::{Duration, Instant},
};

#[cfg(windows)]
pub(super) mod composition;
#[cfg(windows)]
mod d3d11_video;
#[cfg(windows)]
mod presenter;
#[cfg(feature = "ui-fixture")]
pub(super) mod ui_fixture;

enum Frame {
    Raster(RasterFrame),
    #[cfg(windows)]
    Native(Arc<DecodedVideoFrame>),
}

#[derive(Default)]
struct Slot {
    playout: Option<campfire_media::video::FramePlayout>,
    waiting_for_frame: bool,
    raster_activity: Option<Instant>,
    #[cfg(windows)]
    clock: Arc<presenter::FrameClock>,
    visible: Option<Frame>,
    pending: Option<Arc<DecodedVideoFrame>>,
    #[cfg(windows)]
    last_native: u64,
    #[cfg(windows)]
    readback_requested: Option<u64>,
    #[cfg(windows)]
    fallback_native: Option<Arc<DecodedVideoFrame>>,
    #[cfg(windows)]
    raster_drawn: bool,
}

impl Slot {
    fn wake_if_idle(&mut self, paints: &PaintSignal) {
        if std::mem::take(&mut self.waiting_for_frame) {
            paints.request();
        }
    }

    #[cfg(windows)]
    fn accepts_raster(&self, id: u64) -> bool {
        match &self.visible {
            Some(Frame::Native(frame)) => {
                id > frame.frame_id()
                    || (id == frame.frame_id() && self.readback_requested == Some(id))
            }
            Some(Frame::Raster(frame)) => id > frame.id,
            None => true,
        }
    }

    fn take_pending(&mut self) -> Option<Arc<DecodedVideoFrame>> {
        let frame = self.pending.take()?;
        #[cfg(windows)]
        if !self.accepts_raster(frame.frame_id()) {
            return None;
        }
        Some(frame)
    }

    fn raster_ready(&mut self, image: RasterFrame, paints: &PaintSignal) {
        #[cfg(windows)]
        {
            // A newer texture may have arrived while the worker was mapping the old one.
            if !self.accepts_raster(image.id) {
                return;
            }
            if let Some(Frame::Native(previous)) = self.visible.take() {
                self.fallback_native = Some(previous);
                self.clock.changed();
                // A failed native presenter may have no further frames or paint scheduled.
                self.waiting_for_frame = true;
            }
        }
        self.visible = Some(Frame::Raster(image));
        self.raster_activity = Some(Instant::now());
        self.wake_if_idle(paints);
    }

    fn next_paint(&mut self, now: Instant, deadline: Option<Duration>) -> Option<Duration> {
        // Keep the raster upload pipeline primed across normal inter-frame gaps.
        // Do not schedule a permanent 60 Hz timer when a stream goes quiet.
        const FRAME: Duration = Duration::from_micros(16_667);
        let recent = self
            .raster_activity
            .is_some_and(|last| now.saturating_duration_since(last) < Duration::from_millis(100));
        let next = if recent {
            Some(deadline.unwrap_or(FRAME).min(FRAME))
        } else {
            deadline
        };
        // Decoder notifications take the same slot lock after pushing to the
        // playout queue. They cannot race between selecting a frame and arming.
        self.waiting_for_frame = next.is_none();
        next
    }
}

#[derive(Default)]
struct PaintSignal(tokio::sync::Notify);

impl PaintSignal {
    fn request(&self) {
        self.0.notify_one();
    }
}

impl EventSignal for PaintSignal {
    fn next(&self) -> NextEvent<'_> {
        Box::pin(self.0.notified())
    }

    fn begin_drain(&self) {}
}

#[cfg(windows)]
impl Drop for Slot {
    fn drop(&mut self) {
        // A presenter waiting on a silent stream holds only a weak slot reference.
        self.clock.changed();
    }
}

type StreamSlot = Arc<Mutex<Slot>>;
type ConversionQueue = mpsc::SyncSender<Weak<Mutex<Slot>>>;

#[derive(Default)]
struct Mailbox {
    streams: Mutex<HashMap<String, StreamSlot>>,
    conversion: OnceLock<std::io::Result<ConversionQueue>>,
    paints: Arc<PaintSignal>,
}

#[derive(Default, Clone)]
pub struct LiveFrames(Arc<Mailbox>);

impl LiveFrames {
    fn slot(&self, peer: &str) -> Option<StreamSlot> {
        self.0
            .streams
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .get(peer)
            .cloned()
    }

    pub(super) fn start_player(&self, peer: &str, workers: &PlayerWorkers) -> Player {
        let slot = Arc::new(Mutex::new(Slot::default()));
        let destination = Arc::downgrade(&slot);
        let paints = self.0.paints.clone();
        let player = workers.start_decoder(move |_| {
            if let Some(slot) = destination.upgrade() {
                let mut latest = slot.lock().unwrap_or_else(|error| error.into_inner());
                #[cfg(windows)]
                latest.clock.changed();
                latest.wake_if_idle(&paints);
            }
        });
        {
            let mut latest = slot.lock().unwrap_or_else(|error| error.into_inner());
            latest.playout = Some(player.frames());
            latest.waiting_for_frame = true;
        }
        self.0
            .streams
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .insert(peer.to_owned(), slot);
        player
    }

    #[cfg(any(feature = "test-support", all(windows, feature = "ui-fixture")))]
    fn publish(&self, peer: &str, frame: Arc<DecodedVideoFrame>) {
        let slot = self
            .0
            .streams
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .entry(peer.to_owned())
            .or_default()
            .clone();
        let mut latest = slot.lock().unwrap_or_else(|error| error.into_inner());
        self.publish_to(&slot, &mut latest, frame);
        latest.wake_if_idle(&self.0.paints);
        #[cfg(windows)]
        latest.clock.changed();
    }

    fn select_due(&self, slot: &StreamSlot, latest: &mut Slot, now: Instant) -> Option<Duration> {
        let (frame, next) = latest.playout.as_ref()?.take_due(now);
        if let Some(frame) = frame {
            self.publish_to(slot, latest, frame);
        }
        next
    }

    fn publish_to(&self, slot: &StreamSlot, latest: &mut Slot, frame: Arc<DecodedVideoFrame>) {
        #[cfg(windows)]
        if frame.surface().native().is_some() {
            latest.raster_activity = None;
            latest.last_native = frame.frame_id();
            latest.fallback_native = None;
            latest.raster_drawn = false;
            latest.visible = Some(Frame::Native(frame));
            return;
        }
        latest.raster_activity = Some(Instant::now());
        self.queue_raster(slot, latest, frame);
    }

    fn queue_raster(&self, slot: &StreamSlot, latest: &mut Slot, frame: Arc<DecodedVideoFrame>) {
        if latest.pending.replace(frame).is_some() {
            return;
        }
        // One queued wake per peer, however many frames arrive during conversion.
        let queue = self
            .0
            .conversion
            .get_or_init(|| start_converter(self.0.paints.clone()));
        if !queue
            .as_ref()
            .is_ok_and(|queue| queue.try_send(Arc::downgrade(slot)).is_ok())
        {
            latest.pending = None;
        }
    }

    pub(super) fn remove(&self, peer: &str) {
        self.0
            .streams
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .remove(peer);
    }

    #[cfg(windows)]
    fn wake_presenters(&self) {
        let streams = self
            .0
            .streams
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        for slot in streams.values() {
            slot.lock()
                .unwrap_or_else(|error| error.into_inner())
                .clock
                .changed();
        }
    }

    #[cfg(windows)]
    fn native(&self, peer: &str) -> Option<Arc<DecodedVideoFrame>> {
        let slot = self.slot(peer)?;
        let slot = slot.lock().unwrap_or_else(|error| error.into_inner());
        match slot.visible.as_ref()? {
            Frame::Native(frame) => Some(frame.clone()),
            // Keep the last native picture visible until the renderer has uploaded
            // and actually drawn its raster replacement, not merely converted it.
            Frame::Raster(_) => slot.fallback_native.clone(),
        }
    }
}

fn start_converter(paints: Arc<PaintSignal>) -> std::io::Result<ConversionQueue> {
    let (queue, requests) = mpsc::sync_channel::<Weak<Mutex<Slot>>>(64);
    // The receiver exits when the last workspace/window releases the mailbox.
    std::thread::Builder::new()
        .name("campfire-video-raster".into())
        .spawn(move || {
            for request in requests {
                let Some(frame) = request.upgrade().and_then(|slot| {
                    slot.lock()
                        .unwrap_or_else(|error| error.into_inner())
                        .take_pending()
                }) else {
                    continue;
                };
                // Keep only the picture alive while converting, never the slot or its lock.
                let Ok(image) = frame.surface().to_rgba() else {
                    continue;
                };
                let (width, height) = (image.width(), image.height());
                let image = RasterFrame {
                    width,
                    height,
                    id: frame.frame_id(),
                    pixels: image.into_data().into(),
                };
                if let Some(slot) = request.upgrade() {
                    slot.lock()
                        .unwrap_or_else(|error| error.into_inner())
                        .raster_ready(image, &paints);
                }
            }
        })?;
    Ok(queue)
}

impl VideoSource for LiveFrames {
    fn repaint_signal(&self) -> Option<Arc<dyn EventSignal>> {
        Some(self.0.paints.clone())
    }

    fn prepare(&self, peer: &str, now: Instant) -> Option<Duration> {
        let slot = self.slot(peer)?;
        let mut latest = slot.lock().unwrap_or_else(|error| error.into_inner());
        #[cfg(windows)]
        if latest.raster_drawn {
            // record_draw queues an Iced primitive; the window presents it after
            // drawing. Detach the old native plane only on the next redraw so
            // it cannot expose the avatar before that raster paint is visible.
            latest.fallback_native = None;
            latest.raster_drawn = false;
        }
        let next = self.select_due(&slot, &mut latest, now);
        latest.next_paint(now, next)
    }

    fn record_draw(&self, peer: &str, frame_id: u64) {
        if let Some(slot) = self.slot(peer) {
            #[allow(unused_mut)]
            let mut slot = slot.lock().unwrap_or_else(|error| error.into_inner());
            #[cfg(windows)]
            if frame_id > slot.last_native
                || matches!(&slot.visible, Some(Frame::Raster(image)) if image.id == frame_id)
            {
                // Upload may trail the latest conversion. A readback of the
                // paused texture also replaces it, retaining its original ID.
                slot.raster_drawn = slot.fallback_native.is_some();
            }
            if let Some(playout) = &slot.playout {
                playout.record_draw(frame_id);
            }
        }
    }

    fn raster(&self, peer: &str) -> Option<RasterFrame> {
        let slot = self.slot(peer)?;
        let slot = slot.lock().unwrap_or_else(|error| error.into_inner());
        match slot.visible.as_ref()? {
            Frame::Raster(frame) => Some(frame.clone()),
            #[cfg(windows)]
            Frame::Native(_) => None,
        }
    }

    #[cfg(windows)]
    fn open_scene(
        &self,
        hwnd: isize,
    ) -> Option<std::rc::Rc<dyn campfire_application::live_video::NativeScene>> {
        match composition::Scene::open(self.clone(), hwnd) {
            Ok(scene) => Some(std::rc::Rc::new(scene)),
            Err(error) => {
                eprintln!("DirectComposition: {error:#}");
                None
            }
        }
    }

    #[cfg(windows)]
    fn use_raster(&self, peer: &str) {
        let Some(slot) = self.slot(peer) else { return };
        let mut latest = slot.lock().unwrap_or_else(|error| error.into_inner());
        let Some(Frame::Native(frame)) = &latest.visible else {
            return;
        };
        let id = frame.frame_id();
        if latest.readback_requested == Some(id) {
            return;
        }
        frame.request_cpu_presentation();
        if latest
            .pending
            .as_ref()
            .is_some_and(|pending| pending.frame_id() > id)
        {
            return;
        }
        // A stopped sender may never deliver a CPU picture. Share the existing
        // bounded conversion queue, once per displayed texture, even on failure.
        let frame = frame.clone();
        self.queue_raster(&slot, &mut latest, frame);
        if latest.pending.is_some() {
            latest.readback_requested = Some(id);
        }
    }
}

#[cfg(feature = "test-support")]
pub(super) mod fixture_cases {
    use super::*;
    use std::time::{Duration, Instant};

    pub fn live_tile_receives_source_pixels_and_unwatch_releases_the_slot() {
        use std::task::{Context, Waker};

        let frames = LiveFrames::default();
        let size = moq_video::Size::new(32, 16);
        let surface = moq_video::Surface::rgba(&[235, 25, 20, 255].repeat(32 * 16), size).unwrap();
        let decoded = campfire_media::test_support::decoded_frame(surface);
        frames.publish("first", decoded);
        let deadline = Instant::now() + Duration::from_secs(2);
        let image = loop {
            if let Some(frame) = frames.raster("first") {
                break frame;
            }
            assert!(
                Instant::now() < deadline,
                "raster worker did not deliver the frame"
            );
            std::thread::sleep(Duration::from_millis(2));
        };
        assert_eq!((image.width, image.height), (32, 16));
        let pixels = image.pixels;
        assert!(pixels[0] > 200 && pixels[1] < 50 && pixels[2] < 50 && pixels[3] == 255);
        let paused = Instant::now() + Duration::from_secs(2);
        assert_eq!(
            frames.prepare("first", paused),
            None,
            "A still picture kept polling"
        );
        let paints = frames.repaint_signal().unwrap();
        let mut context = Context::from_waker(Waker::noop());
        assert!(paints.next().as_mut().poll(&mut context).is_pending());
        let replacement =
            moq_video::Surface::rgba(&[50, 235, 20, 255].repeat(32 * 16), size).unwrap();
        frames.publish(
            "first",
            campfire_media::test_support::decoded_frame(replacement),
        );
        assert!(paints.next().as_mut().poll(&mut context).is_ready());
        assert!(paints.next().as_mut().poll(&mut context).is_pending());
        assert!(frames.prepare("first", Instant::now()).is_some());
        frames.remove("first");
        assert!(frames.raster("first").is_none());
        assert!(frames.prepare("first", Instant::now()).is_none());
    }
}
