//! Renderer boundary for watched stream tiles. A redraw belongs to the call window.
pub use iced::Rectangle as TileBounds;
pub use iced::widget::image::Handle as ImageHandle;
use iced::{
    Element, Length, Rectangle, Renderer, Theme, mouse,
    widget::{Action, canvas},
    window,
};
use std::{sync::Arc, time::Duration};

#[derive(Clone)]
pub struct RasterFrame {
    pub image: ImageHandle,
    pub width: u32,
    pub height: u32,
}

/// The desktop media adapter replaces its latest frame without growing a UI queue.
pub trait VideoSource: Send + Sync {
    fn raster(&self, peer: &str) -> Option<RasterFrame>;
    #[cfg(windows)]
    fn open_scene(&self, hwnd: isize) -> Option<std::rc::Rc<dyn NativeScene>>;
    #[cfg(windows)]
    fn use_raster(&self, peer: &str);
}

#[cfg(windows)]
pub trait NativeScene {
    fn layer(&self) -> Box<dyn NativeLayer>;
}

#[cfg(windows)]
pub trait NativeLayer {
    /// Presents the newest native texture at logical call-window coordinates.
    fn paint(&mut self, peer: &str, bounds: Rectangle, zoom: f32);
}

/// Owned by the Iced daemon. Native layers are owned by their canvas widget state.
pub struct LiveVideo {
    source: Arc<dyn VideoSource>,
    #[cfg(windows)]
    scene: Option<std::rc::Rc<dyn NativeScene>>,
    #[cfg(windows)]
    zoom: std::cell::Cell<f32>,
    #[cfg(windows)]
    attached: bool,
}

#[cfg(windows)]
pub(crate) fn window_handle(id: window::Id) -> iced::Task<Option<isize>> {
    window::run(id, |window| match window.window_handle().ok()?.as_raw() {
        window::raw_window_handle::RawWindowHandle::Win32(handle) => Some(handle.hwnd.get()),
        _ => None,
    })
}

impl LiveVideo {
    pub fn new(source: Arc<dyn VideoSource>) -> Self {
        Self {
            source,
            #[cfg(windows)]
            scene: None,
            #[cfg(windows)]
            zoom: 1.0.into(),
            #[cfg(windows)]
            attached: false,
        }
    }

    /// Use the same frames in a new window with its own native scene.
    pub(crate) fn for_window(&self) -> Self {
        Self::new(self.source.clone())
    }

    #[cfg(windows)]
    pub(crate) fn attach(&mut self, hwnd: Option<isize>) {
        self.scene = hwnd.and_then(|hwnd| self.source.open_scene(hwnd));
        self.attached = true;
    }

    #[cfg(windows)]
    pub(crate) fn detach(&mut self) {
        self.scene = None;
        self.attached = false;
    }

    #[cfg(windows)]
    pub(crate) fn set_zoom(&self, zoom: f32) {
        self.zoom.set(zoom);
    }

    pub(crate) fn tile<'a, M: 'a>(&'a self, peer: &'a str) -> Element<'a, M> {
        canvas::Canvas::new(Tile { video: self, peer })
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
    }
}

struct Tile<'a> {
    video: &'a LiveVideo,
    peer: &'a str,
}

#[derive(Default)]
struct TileState {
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
        if let canvas::Event::Window(window::Event::RedrawRequested(now)) = event {
            Some(Action::request_redraw_at(
                *now + Duration::from_micros(16_667),
            ))
        } else {
            None
        }
    }

    fn draw(
        &self,
        _state: &TileState,
        renderer: &Renderer,
        _: &Theme,
        bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        #[cfg(windows)]
        if let Some(scene) = &self.video.scene {
            _state
                .layer
                .borrow_mut()
                .get_or_insert_with(|| scene.layer())
                .paint(self.peer, bounds, self.video.zoom.get());
        } else if self.video.attached {
            self.video.source.use_raster(self.peer);
        }
        let Some(frame) = self.video.source.raster(self.peer) else {
            return Vec::new();
        };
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
            &frame.image,
        );
        vec![canvas.into_geometry()]
    }
}
