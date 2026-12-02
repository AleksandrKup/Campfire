//! Latest-frame delivery. Raster conversion runs outside the room controller and GUI.
use campfire_application::live_video::{RasterFrame, VideoSource};
use campfire_media::video::{DecodedVideoFrame, Picture};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, OnceLock, Weak, mpsc},
};

#[cfg(windows)]
pub(super) mod composition;
#[cfg(windows)]
mod d3d11_video;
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
    visible: Option<Frame>,
    pending: Option<Arc<DecodedVideoFrame>>,
    #[cfg(windows)]
    last_native: u64,
    #[cfg(windows)]
    fallback_native: Option<Arc<DecodedVideoFrame>>,
    #[cfg(windows)]
    raster_drawn: bool,
}

type StreamSlot = Arc<Mutex<Slot>>;
type ConversionQueue = mpsc::SyncSender<Weak<Mutex<Slot>>>;

#[derive(Default)]
struct Mailbox {
    streams: Mutex<HashMap<String, StreamSlot>>,
    conversion: OnceLock<std::io::Result<ConversionQueue>>,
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

    pub(super) fn watch(&self, peer: &str, playout: campfire_media::video::FramePlayout) {
        self.0
            .streams
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .insert(
                peer.to_owned(),
                Arc::new(Mutex::new(Slot {
                    playout: Some(playout),
                    ..Slot::default()
                })),
            );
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
    }

    fn publish_to(&self, slot: &StreamSlot, latest: &mut Slot, frame: Arc<DecodedVideoFrame>) {
        #[cfg(windows)]
        if frame.surface().native().is_some() {
            latest.last_native = frame.frame_id();
            latest.fallback_native = None;
            latest.raster_drawn = false;
            latest.visible = Some(Frame::Native(frame));
            return;
        }
        if latest.pending.replace(frame).is_some() {
            return;
        }
        // One queued wake per peer, however many frames arrive during conversion.
        let queue = self.0.conversion.get_or_init(start_converter);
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

fn start_converter() -> std::io::Result<ConversionQueue> {
    let (queue, requests) = mpsc::sync_channel::<Weak<Mutex<Slot>>>(64);
    // The receiver exits when the last workspace/window releases the mailbox.
    std::thread::Builder::new()
        .name("campfire-video-raster".into())
        .spawn(move || {
            for slot in requests.iter().filter_map(|slot| slot.upgrade()) {
                let Some(frame) = slot
                    .lock()
                    .unwrap_or_else(|error| error.into_inner())
                    .pending
                    .take()
                else {
                    continue;
                };
                #[cfg(windows)]
                let Picture::Local(surface) = frame.surface() else {
                    continue;
                };
                #[cfg(not(windows))]
                let Picture::Local(surface) = frame.surface();
                let Ok(image) = surface.to_rgba(&Default::default()) else {
                    continue;
                };
                let (width, height) = (image.width(), image.height());
                let image = RasterFrame {
                    width,
                    height,
                    id: frame.frame_id(),
                    pixels: image.into_data().into(),
                };
                let mut slot = slot.lock().unwrap_or_else(|error| error.into_inner());
                #[cfg(windows)]
                if frame.frame_id() <= slot.last_native {
                    continue;
                }
                #[cfg(windows)]
                if let Some(Frame::Native(previous)) = slot.visible.take() {
                    slot.fallback_native = Some(previous);
                }
                slot.visible = Some(Frame::Raster(image));
            }
        })?;
    Ok(queue)
}

impl VideoSource for LiveFrames {
    fn prepare(&self, peer: &str, now: std::time::Instant) -> Option<std::time::Duration> {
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
        let (frame, next) = latest.playout.as_ref()?.take_due(now);
        if let Some(frame) = frame {
            self.publish_to(&slot, &mut latest, frame);
        }
        next
    }

    fn record_draw(&self, peer: &str, frame_id: u64) {
        if let Some(slot) = self.slot(peer) {
            #[allow(unused_mut)]
            let mut slot = slot.lock().unwrap_or_else(|error| error.into_inner());
            #[cfg(windows)]
            if frame_id > slot.last_native {
                // Upload may trail the newest converted frame. Any ready raster
                // newer than the native picture safely replaces it.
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
        if let Some(frame) = self.native(peer) {
            frame.request_cpu_presentation();
        }
    }
}

#[cfg(feature = "test-support")]
pub(super) mod fixture_cases {
    use super::*;
    use std::time::{Duration, Instant};

    pub fn live_tile_receives_source_pixels_and_unwatch_releases_the_slot() {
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
        frames.remove("first");
        assert!(frames.raster("first").is_none());
    }
}
