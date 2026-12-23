//! Present decoder textures inside Iced windows without a CPU readback.
use super::{LiveFrames, StreamSlot, presenter::Presenter};
use anyhow::Result;
use campfire_application::live_video::{NativeLayer, NativeScene, TileBounds, TileOcclusion};
use campfire_media::NativePicture;
use campfire_media::video::DecodedVideoFrame;
use std::{
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};
use windows::{
    Win32::{
        Foundation::HWND,
        Graphics::{
            DirectComposition::*,
            Dxgi::{Common::*, *},
        },
        UI::HiDpi::GetDpiForWindow,
    },
    core::Interface,
};

struct WindowScene {
    window: HWND,
    device: IDCompositionDevice,
    target: IDCompositionTarget,
    root: IDCompositionVisual,
    visible: Arc<AtomicBool>,
}

pub(super) struct Scene {
    frames: LiveFrames,
    window: Rc<WindowScene>,
}

impl Scene {
    pub(super) fn open(frames: LiveFrames, hwnd: isize) -> Result<Self> {
        let window = HWND(hwnd as _);
        // The handle comes from an open Iced window on its event thread.
        let scene = unsafe {
            let device: IDCompositionDevice = DCompositionCreateDevice2(None)?;
            let target = device.CreateTargetForHwnd(window, true)?;
            let root = device.CreateVisual()?;
            target.SetRoot(&root)?;
            device.Commit()?;
            WindowScene {
                window,
                device,
                target,
                root,
                visible: Arc::new(AtomicBool::new(true)),
            }
        };
        Ok(Self {
            frames,
            window: Rc::new(scene),
        })
    }
}

impl NativeScene for Scene {
    fn set_visible(&self, visible: bool) {
        if self.window.visible.load(Ordering::Acquire) == visible {
            return;
        }
        let root = visible.then_some(&self.window.root);
        if unsafe {
            self.window
                .target
                .SetRoot(root)
                .and_then(|()| self.window.device.Commit())
        }
        .is_ok()
        {
            self.window.visible.store(visible, Ordering::Release);
            self.frames.wake_presenters();
        }
    }

    fn layer(&self) -> Box<dyn NativeLayer> {
        Box::new(Layer {
            frames: self.frames.clone(),
            window: self.window.clone(),
            player: None,
        })
    }
}

struct Layer {
    frames: LiveFrames,
    window: Rc<WindowScene>,
    player: Option<Player>,
}

impl NativeLayer for Layer {
    fn drives_playback(&self, peer: &str) -> bool {
        self.player
            .as_ref()
            .is_some_and(|player| player.peer == peer && player.presenter.running())
    }

    fn paint(&mut self, peer: &str, bounds: TileBounds, occlusions: &[TileOcclusion], zoom: f32) {
        let Some(frame) = self.frames.native(peer) else {
            self.player = None;
            return;
        };
        if let Err(error) = self.present(peer, &frame, bounds, occlusions, zoom) {
            self.player = None;
            if frame.request_cpu_presentation() {
                eprintln!("D3D11 frame presentation: {error:#}");
            }
        }
    }
}

impl Layer {
    fn present(
        &mut self,
        peer: &str,
        frame: &Arc<DecodedVideoFrame>,
        bounds: TileBounds,
        occlusions: &[TileOcclusion],
        zoom: f32,
    ) -> Result<()> {
        let Some(source) = frame.surface().native() else {
            return Ok(());
        };
        let Some(slot) = self.frames.slot(peer) else {
            self.player = None;
            return Ok(());
        };
        if self.player.as_ref().is_none_or(|player| {
            player.peer != peer || !player.presenter.matches(&slot, source, frame.frame_id())
        }) {
            self.player = None;
            self.player = Some(Player::new(
                self.window.clone(),
                peer,
                source,
                &self.frames,
                &slot,
            )?);
        }
        if let Some(player) = &mut self.player {
            player.position(bounds, occlusions, zoom, source)?;
        }
        Ok(())
    }
}

struct Player {
    window: Rc<WindowScene>,
    peer: String,
    visual: IDCompositionVisual,
    regions: Vec<VisualRegion>,
    transform: IDCompositionScaleTransform,
    chain: IDXGISwapChain1,
    presenter: Presenter,
    placement: Option<Placement>,
}

struct Placement {
    pixels: f32,
    bounds: TileBounds,
    occlusions: Vec<TileOcclusion>,
}

struct VisualRegion {
    visual: IDCompositionVisual,
    clip: IDCompositionRectangleClip,
}

#[derive(Clone, Copy)]
struct Edges {
    left: f32,
    top: f32,
    right: f32,
    bottom: f32,
}

impl Edges {
    /// Integer pixel bands stay inside the rounded Iced background. Keeping a bounded
    /// number of bands avoids adding a visual per pixel at high DPI.
    fn rounded_interior(self, radius: f32) -> Vec<Self> {
        let radius = radius
            .ceil()
            .min(((self.right - self.left).min(self.bottom - self.top) * 0.5).floor())
            .max(0.0);
        if radius == 0.0 {
            return vec![self];
        }
        let steps = (radius as usize).min(8);
        let mut bands = Vec::with_capacity(steps * 2 + 1);
        if self.bottom - self.top > radius * 2.0 {
            bands.push(Self {
                top: self.top + radius,
                bottom: self.bottom - radius,
                ..self
            });
        }
        for step in 0..steps {
            let start = (radius * step as f32 / steps as f32).floor();
            let end = (radius * (step + 1) as f32 / steps as f32).floor();
            let distance = radius - start;
            let inset = (radius - (radius * radius - distance * distance).max(0.0).sqrt()).ceil();
            if self.left + inset >= self.right - inset {
                continue;
            }
            bands.push(Self {
                left: self.left + inset,
                right: self.right - inset,
                top: self.top + start,
                bottom: self.top + end,
            });
            bands.push(Self {
                left: self.left + inset,
                right: self.right - inset,
                top: self.bottom - end,
                bottom: self.bottom - start,
            });
        }
        bands
    }

    fn intersection(self, other: Self) -> Option<Self> {
        let overlap = Self {
            left: self.left.max(other.left),
            top: self.top.max(other.top),
            right: self.right.min(other.right),
            bottom: self.bottom.min(other.bottom),
        };
        (overlap.left < overlap.right && overlap.top < overlap.bottom).then_some(overlap)
    }

    fn subtract(self, mask: Self, visible: &mut Vec<Self>) {
        let Some(overlap) = self.intersection(mask) else {
            visible.push(self);
            return;
        };
        let pieces = [
            Self {
                bottom: overlap.top,
                ..self
            },
            Self {
                top: overlap.bottom,
                ..self
            },
            Self {
                right: overlap.left,
                top: overlap.top,
                bottom: overlap.bottom,
                ..self
            },
            Self {
                left: overlap.right,
                top: overlap.top,
                bottom: overlap.bottom,
                ..self
            },
        ];
        visible.extend(
            pieces
                .into_iter()
                .filter(|piece| piece.left < piece.right && piece.top < piece.bottom),
        );
    }
}

impl Player {
    fn new(
        window: Rc<WindowScene>,
        peer: &str,
        source: &dyn NativePicture,
        frames: &LiveFrames,
        slot: &StreamSlot,
    ) -> Result<Self> {
        let device: IDXGIDevice = source.device().cast()?;
        // Swapchain buffers and NV12 textures belong to the same decoder device.
        unsafe {
            let factory: IDXGIFactory2 = device.GetAdapter()?.GetParent()?;
            let descriptor = DXGI_SWAP_CHAIN_DESC1 {
                Width: source.width(),
                Height: source.height(),
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 2,
                Scaling: DXGI_SCALING_STRETCH,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
                AlphaMode: DXGI_ALPHA_MODE_IGNORE,
                ..Default::default()
            };
            let chain =
                factory.CreateSwapChainForComposition(source.device(), &descriptor, None)?;
            let presenter = Presenter::start(
                window.window,
                window.visible.clone(),
                frames,
                slot,
                source,
                chain.clone(),
            )?;
            let visual = window.device.CreateVisual()?;
            let transform = window.device.CreateScaleTransform()?;
            window.root.AddVisual(&visual, true, None)?;
            Ok(Self {
                window,
                peer: peer.into(),
                visual,
                regions: Vec::new(),
                transform,
                chain,
                presenter,
                placement: None,
            })
        }
    }

    fn position(
        &mut self,
        bounds: TileBounds,
        occlusions: &[TileOcclusion],
        zoom: f32,
        source: &dyn NativePicture,
    ) -> Result<()> {
        // Logical Iced coordinates include the user's UI zoom in addition to system DPI.
        let pixels = unsafe { GetDpiForWindow(self.window.window) } as f32 / 96.0 * zoom;
        if self.placement.as_ref().is_some_and(|placement| {
            placement.pixels == pixels
                && placement.bounds == bounds
                && placement.occlusions == occlusions
        }) {
            return Ok(());
        }
        let fit =
            (bounds.width / source.width() as f32).min(bounds.height / source.height() as f32);
        let x = (bounds.x + (bounds.width - source.width() as f32 * fit) * 0.5) * pixels;
        let y = (bounds.y + (bounds.height - source.height() as f32 * fit) * 0.5) * pixels;
        let scale = fit * pixels;
        let mut clips = vec![Edges {
            left: 0.0,
            top: 0.0,
            right: source.width() as f32,
            bottom: source.height() as f32,
        }];
        // The window's native plane is drawn over Iced. Each clipped visual
        // samples the same GPU swapchain, leaving only the control bounds visible below.
        if scale > 0.0 {
            let mut pieces = Vec::new();
            for occlusion in occlusions {
                let mask = occlusion.bounds;
                let rounded = occlusion.corner_radius > 0.0;
                let area = Edges {
                    left: if rounded {
                        (mask.x * pixels).ceil()
                    } else {
                        (mask.x * pixels).floor()
                    },
                    top: if rounded {
                        (mask.y * pixels).ceil()
                    } else {
                        (mask.y * pixels).floor()
                    },
                    right: if rounded {
                        ((mask.x + mask.width) * pixels).floor()
                    } else {
                        ((mask.x + mask.width) * pixels).ceil()
                    },
                    bottom: if rounded {
                        ((mask.y + mask.height) * pixels).floor()
                    } else {
                        ((mask.y + mask.height) * pixels).ceil()
                    },
                };
                let masks = if rounded {
                    area.rounded_interior(occlusion.corner_radius * pixels)
                } else {
                    vec![area]
                };
                for mask in masks {
                    let area = Edges {
                        left: (mask.left - x) / scale,
                        top: (mask.top - y) / scale,
                        right: (mask.right - x) / scale,
                        bottom: (mask.bottom - y) / scale,
                    };
                    for clip in clips.drain(..) {
                        clip.subtract(area, &mut pieces);
                    }
                    std::mem::swap(&mut clips, &mut pieces);
                }
            }
        } else {
            clips.clear();
        }
        self.set_regions(&clips, x, y, scale)?;
        self.placement = Some(Placement {
            pixels,
            bounds,
            occlusions: occlusions.to_vec(),
        });
        Ok(())
    }

    fn set_regions(&mut self, clips: &[Edges], x: f32, y: f32, scale: f32) -> Result<()> {
        unsafe {
            self.transform.SetScaleX2(scale)?;
            self.transform.SetScaleY2(scale)?;
            for region in self.regions.drain(clips.len().min(self.regions.len())..) {
                self.visual.RemoveVisual(&region.visual)?;
            }
            while self.regions.len() < clips.len() {
                let visual = self.window.device.CreateVisual()?;
                let clip = self.window.device.CreateRectangleClip()?;
                visual.SetTransform(&self.transform)?;
                visual.SetClip(&clip)?;
                visual.SetContent(&self.chain)?;
                self.visual.AddVisual(&visual, true, None)?;
                self.regions.push(VisualRegion { visual, clip });
            }
            for (region, area) in self.regions.iter().zip(clips) {
                region.clip.SetLeft2(area.left)?;
                region.clip.SetTop2(area.top)?;
                region.clip.SetRight2(area.right)?;
                region.clip.SetBottom2(area.bottom)?;
                region.visual.SetOffsetX2(x)?;
                region.visual.SetOffsetY2(y)?;
            }
            self.window.device.Commit()?;
        }
        Ok(())
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        // Detaching the visual also removes it when Iced hides a tile under a modal.
        unsafe {
            let _ = self.window.root.RemoveVisual(&self.visual);
            let _ = self.window.device.Commit();
        }
    }
}

#[cfg(feature = "test-support")]
pub(in crate::room_media) mod fixture_cases {
    use super::*;
    use anyhow::{Context, ensure};
    use campfire_media::test_support::{Control, PresentationDevices, RemoteDecoder, VideoEncoder};
    use moq_video::{Frame, I420, Size, Surface};
    use std::time::{Duration, Instant};
    use windows::{
        Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, WINDOW_EX_STYLE, WS_OVERLAPPEDWINDOW,
        },
        core::w,
    };

    struct FixtureWindow(HWND);
    impl Drop for FixtureWindow {
        fn drop(&mut self) {
            // This fixture owns the window and destroys it on its creating thread.
            let _ = unsafe { DestroyWindow(self.0) };
        }
    }

    fn encode_frames(size: Size, count: u64) -> Result<Vec<bytes::Bytes>> {
        let mut input = Frame::new(
            Surface::I420(I420::new(size, vec![96; I420::len(size)?])?),
            moq_net::Timestamp::ZERO,
        );
        let mut encoder = VideoEncoder::new(size.width, size.height, 60, 40_000_000)?;
        let mut packets = Vec::new();
        for index in 0..count {
            input.timestamp = moq_net::Timestamp::from_micros(index * 1_000_000 / 60)?;
            packets.extend(encoder.encode(&input)?);
        }
        packets.extend(encoder.flush()?);
        Ok(packets)
    }

    pub fn native_call_tile_presents_a_4k_decoder_texture() -> Result<()> {
        // Built-in STATIC class, hidden and scoped to the fixture.
        let window = FixtureWindow(unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("STATIC"),
                w!("Campfire video fixture"),
                WS_OVERLAPPEDWINDOW,
                0,
                0,
                800,
                600,
                None,
                None,
                None,
                None,
            )?
        });
        let size = Size::new(3840, 2160);
        let packets = encode_frames(size, 8)?;
        let mut decoder = RemoteDecoder::start(
            &Control::default(),
            Arc::new(PresentationDevices::default()),
        )?;
        let mut frame = None;
        let mut packets = packets.into_iter();
        for packet in &mut packets {
            if let Some(decoded) = decoder.decode(&packet, false)?.frame {
                frame = Some(decoded);
                break;
            }
        }
        let frame = frame.context("Decoder did not return a frame")?;
        ensure!(frame.size() == size && frame.surface().native().is_some());
        let frames = LiveFrames::default();
        frames.publish("fixture", frame.clone());
        let scene = Scene::open(frames.clone(), window.0.0 as isize)?;
        scene.set_visible(false);
        ensure!(
            !scene.window.visible.load(Ordering::Acquire),
            "Could not hide the native video scene"
        );
        scene.set_visible(true);
        ensure!(
            scene.window.visible.load(Ordering::Acquire),
            "Could not restore the native video scene"
        );
        let mut layer = Layer {
            frames,
            window: scene.window.clone(),
            player: None,
        };
        let bounds = TileBounds {
            x: 10.0,
            y: 20.0,
            width: 640.0,
            height: 360.0,
        };
        let occlusion = TileOcclusion {
            bounds: TileBounds {
                x: 14.0,
                y: 24.0,
                width: 25.0,
                height: 26.0,
            },
            corner_radius: 0.0,
        };
        let deadline = Instant::now() + Duration::from_secs(4);
        loop {
            layer.present("fixture", &frame, bounds, &[occlusion], 1.0)?;
            let player = layer.player.as_ref().context("Native layer missing")?;
            ensure!(
                player.regions.len() == 4,
                "Video must surround the tile controls"
            );
            if unsafe { player.chain.GetLastPresentCount()? } > 0 {
                break;
            }
            ensure!(Instant::now() < deadline, "GPU frame was not presented");
            std::thread::sleep(Duration::from_millis(2));
        }
        // No more Iced paints. The decoder must still advance this exact swapchain.
        let chain = layer.player.as_ref().unwrap().chain.clone();
        let first = unsafe { chain.GetLastPresentCount()? };
        let mut advanced = 0;
        for packet in packets {
            if let Some(decoded) = decoder.decode(&packet, false)?.frame {
                layer.frames.publish("fixture", decoded);
                advanced += 1;
                let deadline = Instant::now() + Duration::from_secs(2);
                while unsafe { chain.GetLastPresentCount()? } < first + advanced {
                    ensure!(
                        Instant::now() < deadline,
                        "4K playback depends on repainting Iced"
                    );
                    std::thread::sleep(Duration::from_millis(2));
                }
            }
        }
        ensure!(
            advanced >= 2,
            "Too few decoded frames to check independent playback"
        );
        let rounded = TileOcclusion {
            corner_radius: 9.0,
            ..occlusion
        };
        layer.present("fixture", &frame, bounds, &[rounded], 1.0)?;
        let player = layer
            .player
            .as_ref()
            .context("Rounded native layer missing")?;
        ensure!(
            player.regions.len() > 4,
            "Rounded controls need corner video regions"
        );
        ensure!(
            campfire_application::live_video::VideoSource::raster(&layer.frames, "fixture")
                .is_none(),
            "Rounded controls must not request CPU readback"
        );
        // A paused producer must retain the presented texture while menus, size,
        // and scale change. Rebuilding the swapchain here would flash the avatar.
        let chain = player.chain.clone();
        let presents = unsafe { chain.GetLastPresentCount()? };
        for iteration in 0..120 {
            let zoom = if iteration % 2 == 0 { 1.0 } else { 1.5 };
            let masks = if iteration % 3 == 0 {
                std::slice::from_ref(&rounded)
            } else {
                &[]
            };
            layer.paint("fixture", bounds, masks, zoom);
            let player = layer
                .player
                .as_ref()
                .context("Paused picture disappeared")?;
            ensure!(
                player.chain == chain,
                "A redraw recreated the video swapchain"
            );
            ensure!(unsafe { chain.GetLastPresentCount()? } == presents);
        }

        // A fallback frame is not ready to replace the native plane until Iced
        // finishes its asynchronous upload and acknowledges the raster draw.
        use campfire_application::live_video::VideoSource;
        let raster_frame = campfire_media::test_support::decoded_frame(Surface::rgba(
            &[240, 40, 20, 255].repeat(32 * 16),
            Size::new(32, 16),
        )?);
        let raster_id = raster_frame.frame_id();
        layer.frames.publish("fixture", raster_frame);
        let deadline = Instant::now() + Duration::from_secs(3);
        while layer.frames.raster("fixture").is_none() || layer.drives_playback("fixture") {
            ensure!(
                Instant::now() < deadline,
                "A final raster frame did not wake the native presenter for handoff"
            );
            std::thread::sleep(Duration::from_millis(2));
        }
        ensure!(layer.frames.native("fixture").is_some());
        layer.paint("fixture", bounds, &[], 1.0);
        ensure!(
            layer
                .player
                .as_ref()
                .is_some_and(|player| player.chain == chain)
        );
        // Acknowledging the old native picture must not release it prematurely.
        layer.frames.record_draw("fixture", frame.frame_id());
        ensure!(layer.frames.native("fixture").is_some());
        layer.frames.record_draw("fixture", raster_id);
        ensure!(
            layer.frames.native("fixture").is_some(),
            "The native plane must survive until the raster window paint is presented"
        );
        layer.frames.prepare("fixture", Instant::now());
        ensure!(layer.frames.native("fixture").is_none());
        layer.paint("fixture", bounds, &[], 1.0);
        ensure!(
            layer.player.is_none(),
            "The native player survived the raster handoff"
        );
        layer.frames.remove("fixture");
        ensure!(layer.frames.raster("fixture").is_none());
        timed_playback_without_window_paints(&scene, &mut layer, bounds)?;
        Ok(())
    }

    fn timed_playback_without_window_paints(
        scene: &Scene,
        layer: &mut Layer,
        bounds: TileBounds,
    ) -> Result<()> {
        use campfire_application::live_video::VideoSource;
        use campfire_media::video::PlayerWorkers;
        let size = Size::new(3840, 2160);
        // Encode first, then drive the actual decoder and its bounded playout
        // queue at 60 Hz. Encoder throughput is not a property of presentation.
        let packets = encode_frames(size, 144)?;
        ensure!(packets.len() >= 140);
        let mut packets = packets.into_iter();
        let workers = PlayerWorkers::default();
        let peer = "scheduled";
        let player = layer.frames.start_player(peer, &workers);
        for packet in packets.by_ref().take(6) {
            player.submit(packet);
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        while !layer.drives_playback(peer) {
            layer.frames.prepare(peer, Instant::now());
            layer.paint(peer, bounds, &[], 1.0);
            ensure!(Instant::now() < deadline, "Native playout did not start");
            std::thread::sleep(Duration::from_millis(2));
        }
        let chain = layer.player.as_ref().unwrap().chain.clone();
        std::thread::sleep(Duration::from_millis(200));
        let before = unsafe { chain.GetLastPresentCount()? };
        let start = Instant::now();
        for (index, packet) in packets.by_ref().take(120).enumerate() {
            let due = start + Duration::from_micros(index as u64 * 1_000_000 / 60);
            std::thread::sleep(due.saturating_duration_since(Instant::now()));
            player.submit(packet);
        }
        std::thread::sleep(Duration::from_millis(120));
        let after = unsafe { chain.GetLastPresentCount()? };
        let presented = after - before;
        let sample = player.statistics().playback_sample();
        eprintln!("4K60 without Iced redraws: {presented}/120 presents, {sample:?}");
        ensure!(
            presented >= 108,
            "4K60 playout stalled without a UI repaint"
        );
        ensure!(sample.dropped.decode_errors == 0 && sample.presented_fps > 0);

        scene.set_visible(false);
        for packet in packets {
            player.submit(packet);
            std::thread::sleep(Duration::from_millis(17));
        }
        std::thread::sleep(Duration::from_millis(100));
        ensure!(
            unsafe { chain.GetLastPresentCount()? } == after,
            "Hidden scene still drawing"
        );
        scene.set_visible(true);
        let deadline = Instant::now() + Duration::from_secs(2);
        while unsafe { chain.GetLastPresentCount()? } == after {
            ensure!(
                Instant::now() < deadline,
                "Last hidden frame lost on restore"
            );
            std::thread::sleep(Duration::from_millis(2));
        }
        // A resolution change needs a single Iced rebind. Without a packet
        // after that paint the new presenter must still show the last picture.
        let small = Size::new(1280, 720);
        for packet in encode_frames(small, 10)? {
            player.submit(packet);
            std::thread::sleep(Duration::from_millis(17));
        }
        let deadline = Instant::now() + Duration::from_secs(3);
        while layer.drives_playback(peer) {
            ensure!(
                Instant::now() < deadline,
                "Native resize did not request a rebind"
            );
            std::thread::sleep(Duration::from_millis(2));
        }
        ensure!(
            layer
                .frames
                .native(peer)
                .is_some_and(|frame| frame.size() == small)
        );
        layer.frames.prepare(peer, Instant::now());
        layer.paint(peer, bounds, &[], 1.0);
        let resized = &layer
            .player
            .as_ref()
            .context("Resized layer missing")?
            .chain;
        ensure!(*resized != chain && layer.drives_playback(peer));
        let deadline = Instant::now() + Duration::from_secs(2);
        while unsafe { resized.GetLastPresentCount()? } == 0 {
            ensure!(Instant::now() < deadline, "Resized stream stayed blank");
            std::thread::sleep(Duration::from_millis(2));
        }
        layer.frames.remove(peer);
        let deadline = Instant::now() + Duration::from_secs(2);
        while layer.drives_playback(peer) {
            ensure!(Instant::now() < deadline, "Presenter outlived its stream");
            std::thread::sleep(Duration::from_millis(2));
        }
        layer.paint(peer, bounds, &[], 1.0);
        ensure!(layer.player.is_none());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::Edges;

    fn contains(area: Edges, x: f32, y: f32) -> bool {
        x >= area.left && x < area.right && y >= area.top && y < area.bottom
    }

    #[test]
    fn rounded_control_cutout_preserves_corners_without_overlapping_video_regions() {
        let tile = Edges {
            left: 0.0,
            top: 0.0,
            right: 200.0,
            bottom: 100.0,
        };
        let controls = Edges {
            left: 40.0,
            top: 30.0,
            right: 160.0,
            bottom: 64.0,
        };
        let masks = controls.rounded_interior(9.0);
        assert!(
            masks.len() <= 17,
            "bounded independently of video resolution"
        );
        let mut visible = vec![tile];
        for mask in &masks {
            let mut pieces = Vec::new();
            for region in visible {
                region.subtract(*mask, &mut pieces);
            }
            visible = pieces;
        }
        assert!(
            visible.iter().any(|area| contains(*area, 40.5, 30.5)),
            "video fills the outer corner"
        );
        assert!(
            !visible.iter().any(|area| contains(*area, 100.5, 30.5)),
            "top edge of the controls stays readable"
        );
        assert!(
            !visible.iter().any(|area| contains(*area, 41.5, 47.5)),
            "side edge of the controls stays readable"
        );
        for row in 0..100 {
            for column in 0..200 {
                let x = column as f32 + 0.5;
                let y = row as f32 + 0.5;
                let covers = visible
                    .iter()
                    .chain(&masks)
                    .filter(|area| contains(**area, x, y))
                    .count();
                assert_eq!(covers, 1, "no gaps or overlapping clips at {x},{y}");
            }
        }
    }

    #[test]
    fn rounded_control_masks_stay_bounded_at_high_dpi_and_with_small_controls() {
        for (width, height, radius) in [(400.0, 100.0, 40.0), (12.0, 12.0, 9.0), (4.0, 3.0, 9.0)] {
            let masks = Edges {
                left: 0.0,
                top: 0.0,
                right: width,
                bottom: height,
            }
            .rounded_interior(radius);
            assert!(masks.len() <= 17);
            for area in masks {
                assert!(area.left >= 0.0 && area.right <= width);
                assert!(area.top >= 0.0 && area.bottom <= height);
                assert!(area.left < area.right && area.top < area.bottom);
            }
        }
    }
}
