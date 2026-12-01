//! Present decoder textures inside Iced windows without a CPU readback.
use super::LiveFrames;
use super::d3d11_video::{VideoProcessor, VideoTarget};
use anyhow::{Result, ensure};
use campfire_application::live_video::{NativeLayer, NativeScene, TileBounds};
use campfire_media::NativePicture;
use campfire_media::video::DecodedVideoFrame;
use std::{
    cell::Cell,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::HWND,
        Graphics::{
            Direct3D11::{ID3D11Texture2D, ID3D11VideoProcessorInputView},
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
}

pub(super) struct Scene {
    frames: LiveFrames,
    window: Rc<WindowScene>,
    visible: Cell<bool>,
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
            }
        };
        Ok(Self {
            frames,
            window: Rc::new(scene),
            visible: Cell::new(true),
        })
    }
}

impl NativeScene for Scene {
    fn set_visible(&self, visible: bool) {
        if self.visible.get() == visible {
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
            self.visible.set(visible);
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
    fn paint(&mut self, peer: &str, bounds: TileBounds, zoom: f32) {
        let Some(frame) = self.frames.native(peer) else {
            self.player = None;
            return;
        };
        if let Err(error) = self.present(peer, &frame, bounds, zoom) {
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
        zoom: f32,
    ) -> Result<()> {
        let Some(source) = frame.surface().native() else {
            return Ok(());
        };
        if self
            .player
            .as_ref()
            .is_none_or(|player| player.peer != peer || !player.converter.matches(source))
        {
            self.player = None;
            self.player = Some(Player::new(self.window.clone(), peer, source)?);
        }
        if let Some(player) = &mut self.player {
            player.position(bounds, zoom, source)?;
            player.draw(frame, source, &self.frames)?;
        }
        Ok(())
    }
}

struct Player {
    window: Rc<WindowScene>,
    peer: String,
    visual: IDCompositionVisual,
    transform: IDCompositionScaleTransform,
    chain: IDXGISwapChain1,
    converter: VideoProcessor,
    target: VideoTarget,
    pending: Option<Submission>,
    submitted: Option<u64>,
    placement: Option<[f32; 3]>,
}

struct Submission {
    frame: Arc<DecodedVideoFrame>,
    _input: ID3D11VideoProcessorInputView,
    started: Instant,
    ready: bool,
}

impl Player {
    fn new(window: Rc<WindowScene>, peer: &str, source: &dyn NativePicture) -> Result<Self> {
        let converter = VideoProcessor::new(source)?;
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
            let surface: ID3D11Texture2D = chain.GetBuffer(0)?;
            let target = converter.output(surface)?;
            let visual = window.device.CreateVisual()?;
            let transform = window.device.CreateScaleTransform()?;
            visual.SetTransform(&transform)?;
            visual.SetContent(&chain)?;
            window.root.AddVisual(&visual, true, None)?;
            Ok(Self {
                window,
                peer: peer.into(),
                visual,
                transform,
                chain,
                converter,
                target,
                pending: None,
                submitted: None,
                placement: None,
            })
        }
    }

    fn position(
        &mut self,
        bounds: TileBounds,
        zoom: f32,
        source: &dyn NativePicture,
    ) -> Result<()> {
        // Logical Iced coordinates include the user's UI zoom in addition to system DPI.
        let pixels = unsafe { GetDpiForWindow(self.window.window) } as f32 / 96.0 * zoom;
        let fit =
            (bounds.width / source.width() as f32).min(bounds.height / source.height() as f32);
        let x = (bounds.x + (bounds.width - source.width() as f32 * fit) * 0.5) * pixels;
        let y = (bounds.y + (bounds.height - source.height() as f32 * fit) * 0.5) * pixels;
        let scale = fit * pixels;
        if self.placement == Some([x, y, scale]) {
            return Ok(());
        }
        unsafe {
            self.transform.SetScaleX2(scale)?;
            self.transform.SetScaleY2(scale)?;
            self.visual.SetOffsetX2(x)?;
            self.visual.SetOffsetY2(y)?;
            self.window.device.Commit()?;
        }
        self.placement = Some([x, y, scale]);
        Ok(())
    }

    fn draw(
        &mut self,
        frame: &Arc<DecodedVideoFrame>,
        source: &dyn NativePicture,
        frames: &LiveFrames,
    ) -> Result<()> {
        if let Some(pending) = &mut self.pending {
            if !pending.ready {
                pending.ready = self.converter.completed()?;
            }
            if !pending.ready {
                ensure!(
                    pending.started.elapsed() < Duration::from_secs(1),
                    "D3D11 video conversion timed out"
                );
                return Ok(());
            }
            // Both the decoder texture lease and the input view live until the GPU completes.
            let result = unsafe { self.chain.Present(0, DXGI_PRESENT_DO_NOT_WAIT) };
            if result == DXGI_ERROR_WAS_STILL_DRAWING {
                return Ok(());
            }
            result.ok()?;
            campfire_application::live_video::VideoSource::record_draw(
                frames,
                &self.peer,
                pending.frame.frame_id(),
            );
            self.pending = None;
        }
        if self.submitted != Some(frame.frame_id()) {
            let color = frame
                .surface()
                .color()
                .unwrap_or_else(|| moq_video::Color::infer(frame.size()));
            let view = self.converter.submit(source, color, &self.target)?;
            self.pending = Some(Submission {
                frame: frame.clone(),
                _input: view,
                started: Instant::now(),
                ready: false,
            });
            self.submitted = Some(frame.frame_id());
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
    use anyhow::Context;
    use campfire_media::test_support::{Control, PresentationDevices, RemoteDecoder, VideoEncoder};
    use moq_video::{Frame, I420, Size, Surface};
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
        let mut input = Frame::new(
            Surface::I420(I420::new(size, vec![128; I420::len(size)?])?),
            moq_net::Timestamp::ZERO,
        );
        let mut encoder = VideoEncoder::new(size.width, size.height, 60, 40_000_000)?;
        let mut packets = Vec::new();
        for n in 0..8 {
            input.timestamp = moq_net::Timestamp::from_micros(n * 16_667)?;
            packets.extend(encoder.encode(&input)?);
        }
        packets.extend(encoder.flush()?);
        let mut decoder = RemoteDecoder::start(
            &Control::default(),
            Arc::new(PresentationDevices::default()),
        )?;
        let mut frame = None;
        for packet in packets {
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
            !scene.visible.get(),
            "Could not hide the native video scene"
        );
        scene.set_visible(true);
        ensure!(
            scene.visible.get(),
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
        let deadline = Instant::now() + Duration::from_secs(4);
        loop {
            layer.present("fixture", &frame, bounds, 1.0)?;
            let player = layer.player.as_ref().context("Native layer missing")?;
            if player.pending.is_none() && unsafe { player.chain.GetLastPresentCount()? } > 0 {
                break;
            }
            ensure!(Instant::now() < deadline, "GPU frame was not presented");
            std::thread::sleep(Duration::from_millis(2));
        }
        Ok(())
    }
}
