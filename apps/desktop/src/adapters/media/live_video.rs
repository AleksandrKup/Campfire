//! Latest-frame delivery. Raster conversion runs outside the room controller and GUI.
use super::video::{DecodedVideoFrame, Picture};
use campfire_presentation::live_video::{ImageHandle, RasterFrame, VideoSource};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, OnceLock, Weak, mpsc},
};

#[cfg(windows)]
mod composition;

enum Frame {
    Raster(RasterFrame),
    #[cfg(windows)]
    Native(Arc<DecodedVideoFrame>),
}

#[derive(Default)]
struct Slot {
    visible: Option<Frame>,
    pending: Option<Arc<DecodedVideoFrame>>,
    #[cfg(windows)]
    last_native: u64,
}

type StreamSlot = Arc<Mutex<Slot>>;
type ConversionQueue = mpsc::SyncSender<Weak<Mutex<Slot>>>;

#[derive(Default)]
struct Mailbox {
    streams: Mutex<HashMap<String, StreamSlot>>,
    conversion: OnceLock<std::io::Result<ConversionQueue>>,
}

#[derive(Default, Clone)]
pub(crate) struct LiveFrames(Arc<Mailbox>);

impl LiveFrames {
    fn slot(&self, peer: &str) -> Option<StreamSlot> {
        self.0
            .streams
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .get(peer)
            .cloned()
    }

    pub(crate) fn publish(&self, peer: &str, frame: Arc<DecodedVideoFrame>) {
        // Only the room controller inserts and removes slots. Existing streams allocate no key.
        let slot = self.slot(peer).unwrap_or_else(|| {
            let slot = StreamSlot::default();
            self.0
                .streams
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .insert(peer.into(), slot.clone());
            slot
        });
        let mut latest = slot.lock().unwrap_or_else(|error| error.into_inner());
        #[cfg(windows)]
        if frame.surface.native().is_some() {
            latest.last_native = frame.frame_id();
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
            .is_ok_and(|queue| queue.try_send(Arc::downgrade(&slot)).is_ok())
        {
            latest.pending = None;
        }
    }

    pub(crate) fn remove(&self, peer: &str) {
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
            Frame::Raster(_) => None,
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
                let Picture::Local(surface) = &frame.surface else {
                    continue;
                };
                #[cfg(not(windows))]
                let Picture::Local(surface) = &frame.surface;
                let Ok(image) = surface.to_rgba(&Default::default()) else {
                    continue;
                };
                let (width, height) = (image.width(), image.height());
                let image = RasterFrame {
                    width,
                    height,
                    image: ImageHandle::from_rgba(width, height, image.into_data()),
                };
                let mut slot = slot.lock().unwrap_or_else(|error| error.into_inner());
                #[cfg(windows)]
                if frame.frame_id() <= slot.last_native {
                    continue;
                }
                slot.visible = Some(Frame::Raster(image));
            }
        })?;
    Ok(queue)
}

impl VideoSource for LiveFrames {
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
    ) -> Option<std::rc::Rc<dyn campfire_presentation::live_video::NativeScene>> {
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn live_tile_receives_source_pixels_and_unwatch_releases_the_slot() {
        let frames = LiveFrames::default();
        let size = moq_video::Size::new(32, 16);
        let surface = moq_video::Surface::rgba(&[235, 25, 20, 255].repeat(32 * 16), size).unwrap();
        let decoded = DecodedVideoFrame::picture(Picture::Local(surface), Default::default(), 1, 0);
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
        let ImageHandle::Rgba { pixels, .. } = image.image else {
            panic!("expected raster pixels")
        };
        assert!(pixels[0] > 200 && pixels[1] < 50 && pixels[2] < 50 && pixels[3] == 255);
        frames.remove("first");
        assert!(frames.raster("first").is_none());
    }
}
