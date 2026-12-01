//! Renderer boundary for watched stream tiles in the main window and detached player.
use campfire_application::live_video::VideoSource;
#[cfg(windows)]
use campfire_application::live_video::{NativeLayer, NativeScene, TileBounds};
use iced::{
    Element, Length, Rectangle, Renderer, Theme, mouse,
    widget::{Action, canvas, image::Handle as ImageHandle},
    window,
};
use std::{sync::Arc, time::Duration};

#[cfg(windows)]
mod chrome;
#[cfg(windows)]
pub(crate) use chrome::Chrome;
mod occlusion;
pub(crate) use occlusion::OverlayPlacement;
#[cfg(any(windows, test))]
mod popup;

/// Owned by the Iced daemon. Native layers are owned by their canvas widget state.
pub(crate) struct LiveVideo {
    source: Arc<dyn VideoSource>,
    #[cfg(windows)]
    scene: Option<std::rc::Rc<dyn NativeScene>>,
    #[cfg(windows)]
    zoom: std::cell::Cell<f32>,
    #[cfg(windows)]
    attached: bool,
    #[cfg(windows)]
    occlusions: occlusion::Registry,
}

#[cfg(windows)]
pub(crate) fn window_handle(id: window::Id) -> iced::Task<Option<isize>> {
    window::run(id, |window| match window.window_handle().ok()?.as_raw() {
        window::raw_window_handle::RawWindowHandle::Win32(handle) => Some(handle.hwnd.get()),
        _ => None,
    })
}

impl LiveVideo {
    pub(crate) fn new(source: Arc<dyn VideoSource>) -> Self {
        Self {
            source,
            #[cfg(windows)]
            scene: None,
            #[cfg(windows)]
            zoom: 1.0.into(),
            #[cfg(windows)]
            attached: false,
            #[cfg(windows)]
            occlusions: occlusion::Registry::default(),
        }
    }

    /// Use the same frames in a new window with its own native scene.
    pub(crate) fn for_window(&self) -> Self {
        Self {
            // Window draws are synchronous, and each overlay restores the previous
            // bounds before returning. Sharing allows an outer drop-file dialog to
            // cover both the main window and a detached player's own native scene.
            #[cfg(windows)]
            occlusions: self.occlusions.clone(),
            ..Self::new(self.source.clone())
        }
    }

    pub(crate) fn overlay<'a, Message: 'a>(
        &self,
        content: Element<'a, Message>,
        panel: Option<Element<'a, Message>>,
        placement: OverlayPlacement,
    ) -> Element<'a, Message> {
        occlusion::overlay(
            content,
            panel,
            placement,
            #[cfg(windows)]
            self.occlusions.clone(),
        )
    }

    #[cfg(windows)]
    pub(crate) fn attach(&mut self, hwnd: Option<isize>) {
        self.scene = hwnd.and_then(|hwnd| self.source.open_scene(hwnd));
        self.attached = true;
    }

    #[cfg(windows)]
    pub(crate) fn set_zoom(&self, zoom: f32) {
        self.zoom.set(zoom);
    }

    #[cfg(windows)]
    pub(crate) fn uses_native_composition(&self) -> bool {
        self.scene.is_some()
    }

    pub(crate) fn tile<'a, M: 'a>(&'a self, peer: &'a str) -> Element<'a, M> {
        self.layer(
            peer,
            #[cfg(windows)]
            Layer::Regular,
        )
    }

    #[cfg(windows)]
    pub(crate) fn raster_under_chrome<'a, M: 'a>(&'a self, peer: &'a str) -> Element<'a, M> {
        self.layer(peer, Layer::RasterUnderChrome)
    }

    #[cfg(windows)]
    pub(crate) fn native_above_chrome<'a, M: 'a>(
        &'a self,
        peer: &'a str,
        chrome: Chrome,
    ) -> Element<'a, M> {
        self.layer(peer, Layer::NativeAboveChrome(chrome))
    }

    fn layer<'a, M: 'a>(&'a self, peer: &'a str, #[cfg(windows)] layer: Layer) -> Element<'a, M> {
        canvas::Canvas::new(Tile {
            video: self,
            peer,
            #[cfg(windows)]
            layer,
        })
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
    }
}

#[cfg(windows)]
enum Layer {
    Regular,
    RasterUnderChrome,
    NativeAboveChrome(Chrome),
}

struct Tile<'a> {
    video: &'a LiveVideo,
    peer: &'a str,
    #[cfg(windows)]
    layer: Layer,
}

#[derive(Default)]
struct TileState {
    raster: std::cell::RefCell<Option<(u64, ImageHandle)>>,
    #[cfg(windows)]
    layer: std::cell::RefCell<Option<Box<dyn NativeLayer>>>,
}

impl<M> canvas::Program<M> for Tile<'_> {
    type State = TileState;

    fn update(
        &self,
        _: &mut TileState,
        event: &canvas::Event,
        _: Rectangle,
        _: mouse::Cursor,
    ) -> Option<Action<M>> {
        #[cfg(windows)]
        if matches!(self.layer, Layer::RasterUnderChrome) {
            return None;
        }
        if let canvas::Event::Window(window::Event::RedrawRequested(now)) = event {
            let cadence = Duration::from_micros(16_667);
            let delay = self
                .video
                .source
                .prepare(self.peer, *now)
                .unwrap_or(cadence);
            Some(Action::request_redraw_at(*now + delay.min(cadence)))
        } else {
            None
        }
    }

    fn draw(
        &self,
        state: &TileState,
        renderer: &Renderer,
        _: &Theme,
        bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        #[cfg(windows)]
        {
            let paint_native =
                |occlusions: &[campfire_application::live_video::TileOcclusion]| {
                    if let Some(scene) = &self.video.scene {
                        let mut native = state.layer.borrow_mut();
                        let native = native.get_or_insert_with(|| scene.layer());
                        let mut paint =
                            |occlusions: &[campfire_application::live_video::TileOcclusion]| {
                                native.paint(
                                    self.peer,
                                    TileBounds {
                                        x: bounds.x,
                                        y: bounds.y,
                                        width: bounds.width,
                                        height: bounds.height,
                                    },
                                    occlusions,
                                    self.video.zoom.get(),
                                );
                            };
                        self.video.occlusions.with_bounds(|panels| {
                            if panels.is_empty() {
                                paint(occlusions);
                            } else {
                                let mut combined =
                                    Vec::with_capacity(occlusions.len() + panels.len());
                                combined.extend_from_slice(occlusions);
                                combined.extend(panels.iter().map(|bounds| {
                                    campfire_application::live_video::TileOcclusion {
                                        bounds: TileBounds {
                                            x: bounds.x,
                                            y: bounds.y,
                                            width: bounds.width,
                                            height: bounds.height,
                                        },
                                        corner_radius: 0.0,
                                    }
                                }));
                                paint(&combined);
                            }
                        });
                    } else if self.video.attached {
                        self.video.source.use_raster(self.peer);
                    }
                };
            match &self.layer {
                Layer::Regular => paint_native(&[]),
                Layer::NativeAboveChrome(chrome) => {
                    chrome.with_bounds(paint_native);
                    return Vec::new();
                }
                Layer::RasterUnderChrome => {
                    // This widget can retain its state if native chrome becomes active.
                    state.layer.borrow_mut().take();
                }
            }
        }
        let Some(frame) = self.video.source.raster(self.peer) else {
            state.raster.borrow_mut().take();
            return Vec::new();
        };
        self.video.source.record_draw(self.peer, frame.id);
        let mut raster = state.raster.borrow_mut();
        if raster.as_ref().is_some_and(|(id, _)| *id != frame.id) {
            *raster = None;
        }
        let (_, handle) = raster.get_or_insert_with(|| {
            (
                frame.id,
                ImageHandle::from_rgba(frame.width, frame.height, frame.pixels),
            )
        });
        let scale = (bounds.width / frame.width as f32).min(bounds.height / frame.height as f32);
        let width = frame.width as f32 * scale;
        let height = frame.height as f32 * scale;
        let mut canvas = canvas::Frame::new(renderer, bounds.size());
        canvas.draw_image(
            Rectangle {
                x: (bounds.width - width) * 0.5,
                y: (bounds.height - height) * 0.5,
                width,
                height,
            },
            &*handle,
        );
        vec![canvas.into_geometry()]
    }
}
