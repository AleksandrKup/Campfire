//! Present decoder textures inside Iced windows without a CPU readback.
mod cutouts;
mod motion;
use super::{LiveFrames, StreamSlot, presenter::Presenter};
use anyhow::Result;
use campfire_application::live_video::{
    NativeLayer, NativeScene, TileBounds, TileOcclusion, VideoSource,
};
use campfire_media::NativePicture;
use campfire_media::video::DecodedVideoFrame;
use cutouts::Geometry;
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
    sprites: std::cell::RefCell<std::rc::Weak<motion::Surfaces>>,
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
                sprites: Default::default(),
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
    fn animate(
        &self,
        regions: &[TileBounds],
        sprites: &[campfire_application::live_video::motion::Sprite],
    ) -> Option<Box<dyn campfire_application::live_video::motion::Layer>> {
        motion::attach(&self.window, regions, sprites).ok()
    }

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
        // A stopped presenter wakes Iced after a failed Present. Request the
        // last texture only if a visible tile still needs it on that redraw.
        if !self.drives_playback(peer) && self.window.visible.load(Ordering::Acquire) {
            self.frames.use_raster(peer);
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
    transform: IDCompositionScaleTransform,
    #[cfg(feature = "test-support")]
    chain: IDXGISwapChain1,
    presenter: Presenter,
    placement: Option<Placement>,
}

struct Placement {
    geometry: Geometry,
    pixels: f32,
    bounds: TileBounds,
    occlusions: Vec<TileOcclusion>,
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
                AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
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
            // Bind once. Hover, popups and slider motion must never detach
            // this surface or multiply it into separately clipped visuals.
            visual.SetTransform(&transform)?;
            visual.SetContent(&chain)?;
            window.root.AddVisual(&visual, true, None)?;
            Ok(Self {
                window,
                peer: peer.into(),
                visual,
                transform,
                #[cfg(feature = "test-support")]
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
        let geometry = Geometry::fitted(bounds, pixels, source.width(), source.height());
        if self
            .placement
            .as_ref()
            .is_none_or(|old| old.geometry != geometry)
        {
            unsafe {
                self.transform.SetScaleX2(geometry.scale)?;
                self.transform.SetScaleY2(geometry.scale)?;
                self.visual.SetOffsetX2(geometry.x)?;
                self.visual.SetOffsetY2(geometry.y)?;
                self.window.device.Commit()?;
            }
        }
        self.presenter
            .set_cutouts(geometry.cutouts(occlusions, pixels));
        self.placement = Some(Placement {
            geometry,
            pixels,
            bounds,
            occlusions: occlusions.to_vec(),
        });
        Ok(())
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        // An actual unwatch or a change of video device releases the plane.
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
        // Keep the native motion layer on the same composition target as video.
        // Changes to the modal veil must not restart the frame presenter.
        let scene_region = TileBounds {
            x: 0.,
            y: 0.,
            width: 64.,
            height: 128.,
        };
        let ornaments = animated_ornaments();
        let mut motion = scene
            .animate(&[scene_region], &ornaments)
            .context("Could not create native ornament")?;
        ensure!(motion.place(scene_region, 1., 1.));
        let uploads = scene.window.sprites.borrow().clone();
        ensure!(uploads.upgrade().is_some());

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
            ensure!(unsafe { player.chain.GetDesc1()? }.AlphaMode == DXGI_ALPHA_MODE_PREMULTIPLIED);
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
        let video_surface = player.visual.clone();
        ensure!(
            layer.frames.raster("fixture").is_none(),
            "Rounded controls must not request CPU readback"
        );
        // A paused producer must retain the presented texture while menus, size,
        // and scale change. Rebuilding the swapchain here would flash the avatar.
        let chain = player.chain.clone();

        for iteration in 0..120 {
            let zoom = if iteration % 2 == 0 { 1.0 } else { 1.5 };
            ensure!(motion.place(
                scene_region,
                zoom,
                if iteration % 2 == 0 { 1. } else { 0.36 }
            ));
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
            ensure!(
                player.visual == video_surface,
                "Layout replaced the native visual"
            );
        }

        // Fullscreen on a 1920×1080 display. The call toolbar uses the bottom 68 px.
        let fullscreen = TileBounds {
            x: 74.67,
            y: 8.0,
            width: 1770.66,
            height: 996.0,
        };
        let mask = |x, y, width, height, corner_radius| TileOcclusion {
            bounds: TileBounds {
                x,
                y,
                width,
                height,
            },
            corner_radius,
        };
        let controls = [
            mask(78.67, 12.0, 25.0, 25.0, 0.0),
            mask(1781.33, 12.0, 60.0, 21.0, 0.0),
            mask(78.67, 971.0, 87.0, 24.0, 0.0),
            mask(1799.33, 966.0, 42.0, 34.0, 9.0),
        ];
        let tooltip = [mask(1020.0, 989.0, 220.0, 32.0, 0.0)];
        let cover = [mask(0.0, 0.0, 1920.0, 1080.0, 0.0)];
        let paused_moves: [&[TileOcclusion]; 6] = [&controls, &[], &tooltip, &cover, &tooltip, &[]];
        // Rapid zoom changes above may still be in the GPU queue. A present
        // from the previous layout cannot acknowledge the next mask.
        let await_layout = |player: &Player| -> Result<()> {
            let deadline = Instant::now() + Duration::from_secs(2);
            while !player.presenter.caught_up() {
                ensure!(
                    player.presenter.running() && Instant::now() < deadline,
                    "The GPU worker did not apply the current layout"
                );
                std::thread::sleep(Duration::from_millis(1));
            }
            Ok(())
        };
        let paused = layer.player.as_ref().context("missing paused layer")?;
        await_layout(paused)?;
        let paused_frames = paused.presenter.presented_frames();
        // Exercise the real GPU worker with a paused producer too: a mask
        // change repaints once, identical subsequent motions must do no work.
        for path in paused_moves.into_iter().cycle().take(120) {
            let previous = unsafe { chain.GetLastPresentCount()? };
            layer.paint("fixture", fullscreen, path, 1.0);
            let player = layer.player.as_ref().context("lost visual")?;
            ensure!(player.chain == chain && player.visual == video_surface);
            await_layout(player)?;
            ensure!(
                player.presenter.presented_frames() == paused_frames,
                "A mask-only redraw counted as a new video frame"
            );
            ensure!(
                unsafe { chain.GetLastPresentCount()? } == previous.wrapping_add(1),
                "A new mask must repaint the paused frame exactly once"
            );
        }
        let idle = unsafe { chain.GetLastPresentCount()? };
        for _ in 0..1000 {
            layer.paint("fixture", fullscreen, &[], 1.0);
        }
        await_layout(layer.player.as_ref().context("missing idle layer")?)?;
        std::thread::sleep(Duration::from_millis(60));
        ensure!(
            unsafe { chain.GetLastPresentCount()? } == idle,
            "Identical input repainted the video"
        );
        eprintln!(
            "Fullscreen hover: 120 mask changes, same visual and swapchain, no idle presents"
        );
        // Exercise the real video processor's alpha output, including old drivers.
        super::super::d3d11_video::verify_mask_pixels(frame.surface().native().unwrap())?;
        // A fallback frame is not ready to replace the native plane until Iced
        // finishes its asynchronous upload and acknowledges the raster draw.
        verify_paused_fallback(&layer.frames, &frame)?;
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
        // Keep all ornaments running through 4K60, hover and hide/restore.
        timed_playback(
            &scene,
            &mut layer,
            fullscreen,
            [&controls, &[], &tooltip, &[]],
        )?;
        drop(motion);
        ensure!(
            uploads.upgrade().is_none(),
            "motion uploads survived the final layer"
        );
        Ok(())
    }

    fn verify_paused_fallback(frames: &LiveFrames, frame: &Arc<DecodedVideoFrame>) -> Result<()> {
        let peer = "paused";
        let newer = frames.native("fixture").context("Missing newer texture")?;
        ensure!(newer.frame_id() > frame.frame_id());
        frames.publish(peer, frame.clone());
        ensure!(frames.0.conversion.get().is_none(), "Unrequested readback");
        frames.use_raster(peer);
        let deadline = Instant::now() + Duration::from_secs(3);
        let image = loop {
            if let Some(image) = frames.raster(peer) {
                break image;
            }
            ensure!(Instant::now() < deadline, "Fallback required a new packet");
            std::thread::sleep(Duration::from_millis(2));
        };
        ensure!(image.id == frame.frame_id());
        ensure!(Size::new(image.width, image.height) == frame.size());
        ensure!(image.pixels.len() == (image.width * image.height * 4) as usize);
        ensure!(image.pixels[3] == 255);
        frames.prepare(peer, Instant::now());
        ensure!(frames.native(peer).is_some());
        frames.record_draw(peer, image.id);
        ensure!(frames.native(peer).is_some());
        ensure!(
            frames
                .prepare(peer, Instant::now() + Duration::from_secs(1))
                .is_none()
        );
        ensure!(frames.native(peer).is_none());
        frames.remove(peer);

        // Hold one request exactly between dequeue and completion, without a
        // second worker or any timing assumptions about the GPU.
        let held = LiveFrames::default();
        let (send, receive) = std::sync::mpsc::sync_channel(1);
        ensure!(held.0.conversion.set(Ok(send)).is_ok());
        held.publish(peer, frame.clone());
        held.use_raster(peer);
        let slot = receive.try_recv()?.upgrade().context("Missing slot")?;
        let pending = slot
            .lock()
            .unwrap()
            .take_pending()
            .context("Missing readback")?;
        ensure!(Arc::ptr_eq(&pending, frame));
        for _ in 0..100 {
            held.use_raster(peer);
        }
        ensure!(receive.try_recv().is_err(), "Repeated texture readback");
        held.publish(peer, newer.clone());
        slot.lock().unwrap().raster_ready(image, &held.0.paints);
        ensure!(
            held.raster(peer).is_none(),
            "Stale readback replaced a new texture"
        );
        ensure!(
            held.native(peer)
                .is_some_and(|current| Arc::ptr_eq(&current, &newer))
        );
        drop(slot);
        held.use_raster(peer);
        held.remove(peer);
        ensure!(
            receive.try_recv()?.upgrade().is_none(),
            "Unwatch retained queued work"
        );
        Ok(())
    }

    fn animated_ornaments() -> Vec<campfire_application::live_video::motion::Sprite> {
        use campfire_application::live_video::motion::{Curve, Sprite, Transform};
        (0..96)
            .map(|index| {
                let progress = index as f32 / 96.;
                let wave = |mean, amplitude| Curve::Sine {
                    mean,
                    amplitude,
                    radians_per_second: 2.,
                    phase: progress * std::f32::consts::TAU,
                };
                let pivot = [2., 2.];
                let transform = match index % 4 {
                    0 => None,
                    1 => Some(Transform::Rotate {
                        pivot,
                        degrees: wave(0., 25.),
                    }),
                    2 => Some(Transform::Scale {
                        pivot,
                        factor: wave(1., 0.1),
                    }),
                    _ => Some(Transform::ShearStretch {
                        skew: wave(0., 0.1),
                        height: wave(1., 0.1),
                    }),
                };
                Sprite {
                    width: 8,
                    height: 8,
                    pixels: vec![255; 8 * 8 * 4],
                    left: wave(6. + (index % 8) as f32 * 6., 4.),
                    top: Curve::Loop {
                        start: 0.,
                        distance: 120.,
                        period: 1.5,
                        progress,
                    },
                    opacity: wave(0.5, 0.5),
                    transform,
                }
            })
            .collect()
    }

    fn timed_playback(
        scene: &Scene,
        layer: &mut Layer,
        bounds: TileBounds,
        hover_path: [&[TileOcclusion]; 4],
    ) -> Result<()> {
        use campfire_media::video::PlayerWorkers;
        let size = Size::new(3840, 2160);
        // Encode first, then drive the actual decoder and its bounded playout
        // queue at 60 Hz. Encoder throughput is not a property of presentation.
        let packets = encode_frames(size, 294)?;
        ensure!(packets.len() >= 290);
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
        let native = layer.player.as_ref().context("missing native player")?;
        let chain = native.chain.clone();
        std::thread::sleep(Duration::from_millis(200));
        let before = unsafe { chain.GetLastPresentCount()? };
        let initial_frames = native.presenter.presented_frames();
        let start = Instant::now();
        for (index, packet) in packets.by_ref().take(120).enumerate() {
            let due = start + Duration::from_micros(index as u64 * 1_000_000 / 60);
            std::thread::sleep(due.saturating_duration_since(Instant::now()));
            player.submit(packet);
        }
        std::thread::sleep(Duration::from_millis(120));
        let after = unsafe { chain.GetLastPresentCount()? };
        let presented = after - before;
        let before_hover = native.presenter.presented_frames();
        let without_hover = before_hover - initial_frames;
        let sample = player.statistics().playback_sample();
        eprintln!("4K60 without Iced redraws: {presented}/120 presents, {sample:?}");
        ensure!(
            presented >= 108,
            "4K60 playout stalled without a UI repaint"
        );
        ensure!(sample.dropped.decode_errors == 0 && sample.presented_fps > 0);

        let visual = native.visual.clone();
        let initial = player.statistics().playback_details();
        let start = Instant::now();
        for (index, packet) in packets.by_ref().take(120).enumerate() {
            let due = start + Duration::from_micros(index as u64 * 1_000_000 / 60);
            std::thread::sleep(due.saturating_duration_since(Instant::now()));
            player.submit(packet);
            // Change the overlay even more often than a normal pointer crossing.
            layer.paint(peer, bounds, hover_path[index % hover_path.len()], 1.0);
            let current = layer.player.as_ref().context("missing moving video")?;
            ensure!(current.chain == chain && current.visual == visual);
        }
        std::thread::sleep(Duration::from_millis(120));
        let after = unsafe { chain.GetLastPresentCount()? };
        let details = player.statistics().playback_details();
        let decoded = details.frames - initial.frames;
        let skipped = details.dropped.before_present - initial.dropped.before_present;
        eprintln!(
            "4K60 during fullscreen hover: {decoded}/120 decoded, {skipped} replaced, {} FPS shown, {} FPS decoded",
            details.presented_fps, details.decoded_fps
        );
        let native = layer.player.as_ref().context("missing moving video")?;
        let with_hover = native.presenter.presented_frames() - before_hover;
        eprintln!(
            "4K60 unique frames presented: {without_hover}/120 without hover, {with_hover}/120 with hover"
        );
        ensure!(
            without_hover >= 108 && with_hover >= 108,
            "Expected at least 108 unique video frames presented in each 120-frame interval"
        );
        ensure!(details.dropped.decode_errors == 0 && decoded.saturating_sub(skipped) >= 108);
        ensure!(
            details.presented_fps > 0 && details.presented_fps <= details.decoded_fps + 2,
            "Mask changes must not inflate stream FPS"
        );

        // Keep the window active and cover just this tile. The first transparent
        // present hides it. Decode must keep up, with no more presents until
        // the dialog goes away, including when the sender has since paused.
        let cover = [TileOcclusion {
            bounds,
            corner_radius: 0.0,
        }];
        layer.paint(peer, bounds, &cover, 1.0);
        let deadline = Instant::now() + Duration::from_secs(2);
        while unsafe { chain.GetLastPresentCount()? } == after {
            ensure!(Instant::now() < deadline, "Covered video did not clear");
            std::thread::sleep(Duration::from_millis(2));
        }
        let hidden = unsafe { chain.GetLastPresentCount()? };
        for packet in packets.by_ref().take(30) {
            player.submit(packet);
            layer.paint(peer, bounds, &cover, 1.0);
            std::thread::sleep(Duration::from_millis(17));
        }
        std::thread::sleep(Duration::from_millis(100));
        let decoded = player.statistics().playback_details().frames - details.frames;
        let redraws = unsafe { chain.GetLastPresentCount()? } - hidden;
        eprintln!("4K60 covered tile: {decoded}/30 decoded, {redraws} additional presents");
        ensure!(
            decoded >= 27 && redraws == 0,
            "Covered tile still presenting or decoder stalled"
        );
        layer.paint(peer, bounds, &[], 1.0);
        let deadline = Instant::now() + Duration::from_secs(2);
        while unsafe { chain.GetLastPresentCount()? } == hidden {
            ensure!(
                Instant::now() < deadline,
                "Uncover required an additional packet"
            );
            std::thread::sleep(Duration::from_millis(2));
        }
        let after = unsafe { chain.GetLastPresentCount()? };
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
