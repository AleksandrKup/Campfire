//! Renderer boundary for watched stream tiles in the main window and detached player.
use campfire_application::live_video::VideoSource;
#[cfg(windows)]
use campfire_application::live_video::{NativeLayer, NativeScene, TileBounds};
use iced::{
    Element, Event, Length, Rectangle, Renderer, Size, Theme,
    advanced::{
        Clipboard, Layout, Shell, Widget, image, layout, renderer,
        widget::{Tree, tree},
    },
    mouse, window,
};
use std::{sync::Arc, time::Duration};
mod raster;
#[cfg(test)]
mod raster_tests;

#[cfg(windows)]
mod chrome;
#[cfg(windows)]
pub(crate) use chrome::Chrome;
mod occlusion;
pub(crate) use occlusion::OverlayPlacement;
#[cfg(any(windows, test))]
mod popup;

/// Keep the video widget mounted while the pointer moves. On Windows only
/// controls actually drawn register cutouts in the native video plane.
pub(crate) fn controls_on_hover<'a, Message: 'a>(
    controls: impl Into<Element<'a, Message>>,
) -> Element<'a, Message> {
    iced::widget::hover(
        iced::widget::space()
            .width(Length::Fill)
            .height(Length::Fill),
        controls,
    )
}

/// Owned by the Iced daemon. Native layers are owned by their tile widget state.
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
#[derive(Clone)]
pub(crate) struct Composition {
    pub(crate) scene: std::rc::Rc<dyn NativeScene>,
    pub(crate) zoom: f32,
    masks: occlusion::Registry,
}

#[cfg(windows)]
impl Composition {
    #[cfg(test)]
    pub(crate) fn for_test(scene: std::rc::Rc<dyn NativeScene>) -> Self {
        Self {
            scene,
            zoom: 1.,
            masks: Default::default(),
        }
    }

    pub(crate) fn decoration_regions(&self, area: Rectangle) -> (f32, Vec<TileBounds>) {
        self.masks.decoration_regions(area)
    }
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

    pub(crate) fn repaint_signal(
        &self,
    ) -> Option<Arc<dyn campfire_application::session::EventSignal>> {
        self.source.repaint_signal()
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
    pub(crate) fn set_visible(&self, visible: bool) {
        if let Some(scene) = self.scene.as_ref() {
            scene.set_visible(visible);
        }
    }

    #[cfg(windows)]
    pub(crate) fn uses_native_composition(&self) -> bool {
        self.scene.is_some()
    }

    #[cfg(windows)]
    pub(crate) fn composition(&self) -> Option<Composition> {
        Some(Composition {
            scene: self.scene.clone()?,
            zoom: self.zoom.get(),
            masks: self.occlusions.clone(),
        })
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
        Element::new(Tile {
            video: self,
            peer,
            #[cfg(windows)]
            layer,
        })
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
    raster: std::cell::RefCell<raster::Uploads<image::Allocation>>,
    staged_upload: std::cell::RefCell<Option<StagedUpload>>,
    #[cfg(windows)]
    layer: std::cell::RefCell<Option<Box<dyn NativeLayer>>>,
}

impl TileState {
    fn discard_raster(&self) {
        self.staged_upload.borrow_mut().take();
        self.raster.borrow_mut().select(None);
    }

    fn hide(&self) {
        self.discard_raster();
        // DirectComposition is not clipped by Iced's viewport.
        #[cfg(windows)]
        self.layer.borrow_mut().take();
    }
}

/// Hiding a window may stop all draw callbacks. Release the video surfaces
/// immediately, without throwing away scroll positions or editor state.
pub(crate) fn release_window_tiles(tree: &Tree) {
    if tree.tag == tree::Tag::of::<TileState>() {
        tree.state.downcast_ref::<TileState>().hide();
    } else {
        for child in &tree.children {
            release_window_tiles(child);
        }
    }
}

struct StagedUpload {
    handle: image::Handle,
    completion: raster::Completion<image::Allocation>,
}

impl StagedUpload {
    fn lease(self, renderer: &mut Renderer) {
        iced::advanced::Renderer::allocate_image(renderer, &self.handle, move |result| {
            if let Ok(allocation) = result {
                self.completion.complete(allocation);
            }
        });
    }
}

impl<M> Widget<M, Theme, Renderer> for Tile<'_> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<TileState>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(TileState::default())
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fill)
    }

    fn layout(&mut self, _: &mut Tree, _: &Renderer, limits: &layout::Limits) -> layout::Node {
        layout::atomic(limits, Length::Fill, Length::Fill)
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        _: mouse::Cursor,
        renderer: &Renderer,
        _: &mut dyn Clipboard,
        shell: &mut Shell<'_, M>,
        viewport: &Rectangle,
    ) {
        let Event::Window(window::Event::RedrawRequested(now)) = event else {
            return;
        };
        let state = tree.state.downcast_ref::<TileState>();
        if layout.bounds().intersection(viewport).is_none() {
            state.hide();
            return;
        }
        #[cfg(windows)]
        let (prepare, paint_raster) = match self.layer {
            Layer::RasterUnderChrome => (false, true),
            Layer::NativeAboveChrome(_) | Layer::Regular => {
                if state
                    .layer
                    .borrow()
                    .as_ref()
                    .is_some_and(|layer| layer.drives_playback(self.peer))
                {
                    return;
                }
                (true, matches!(self.layer, Layer::Regular))
            }
        };
        #[cfg(not(windows))]
        let (prepare, paint_raster) = (true, true);
        if prepare && let Some(delay) = self.video.source.prepare(self.peer, *now) {
            shell.request_redraw_at(*now + delay);
        }
        // On a newly mounted tile a paused stream has no next deadline.
        // The first draw only primes wgpu. Small synchronous uploads don't
        // wake Iced, so arrange a second draw to acquire the image.
        let follow_up = *now + Duration::from_micros(16_667);
        if paint_raster && shell.redraw_request() > window::RedrawRequest::At(follow_up) {
            let raster = state.raster.borrow();
            if raster.is_pending()
                || (matches!(renderer, Renderer::Primary(_))
                    && self
                        .video
                        .source
                        .raster(self.peer)
                        .is_some_and(|frame| raster.needs_upload(self.peer, frame.id)))
            {
                shell.request_redraw_at(follow_up);
            }
        }
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        _: &Theme,
        _: &renderer::Style,
        layout: Layout<'_>,
        _: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let state = tree.state.downcast_ref::<TileState>();
        let bounds = layout.bounds();
        if bounds.intersection(viewport).is_none() {
            state.hide();
            return;
        }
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
                                combined
                                    .extend(panels.iter().copied().map(occlusion::Mask::native));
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
                    state.discard_raster();
                    return;
                }
                Layer::RasterUnderChrome => {
                    // This widget can retain its state if native chrome becomes active.
                    state.layer.borrow_mut().take();
                }
            }
        }
        let Some(frame) = self.video.source.raster(self.peer) else {
            state.discard_raster();
            return;
        };
        let mut raster = state.raster.borrow_mut();
        let changed = raster.select(Some(self.peer));
        // The previous paint primed wgpu's RGBA upload path. Join only work for
        // the current stream to avoid uploading an old tile after reordering.
        if let Some(upload) = state.staged_upload.borrow_mut().take() {
            if changed {
                drop(upload);
            } else {
                upload.lease(renderer);
            }
            raster.poll();
        }
        if let Some(completion) = raster.begin(frame.id) {
            let handle = image::Handle::from_rgba(frame.width, frame.height, frame.pixels);
            let upload = StagedUpload { handle, completion };
            if matches!(renderer, Renderer::Primary(_)) {
                // Iced 0.14 processes RGBA uploads before applying opacity. This
                // priming image is invisible; the last completed image stays below.
                image::Renderer::draw_image(
                    renderer,
                    image::Image::new(&upload.handle).opacity(0.0_f32),
                    bounds,
                    *viewport,
                );
                *state.staged_upload.borrow_mut() = Some(upload);
            } else {
                // tiny-skia loads RGBA synchronously without a GPU or a relayout.
                upload.lease(renderer);
                raster.poll();
            }
        }
        let Some((id, allocation)) = raster.current() else {
            return;
        };
        let size = allocation.size();
        let scale = (bounds.width / size.width as f32).min(bounds.height / size.height as f32);
        let width = size.width as f32 * scale;
        let height = size.height as f32 * scale;
        image::Renderer::draw_image(
            renderer,
            image::Image::new(allocation.handle()),
            Rectangle {
                x: bounds.x + (bounds.width - width) * 0.5,
                y: bounds.y + (bounds.height - height) * 0.5,
                width,
                height,
            },
            *viewport,
        );
        self.video.source.record_draw(self.peer, *id);
    }
}
