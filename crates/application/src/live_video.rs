//! Latest watched frames and native window composition for stream tiles.
#[derive(Clone)]
pub struct RasterFrame {
    /// Identifies the decoded frame across tiles and redraws.
    pub id: u64,
    pub pixels: bytes::Bytes,
    pub width: u32,
    pub height: u32,
}

/// The desktop media adapter replaces its latest frame without growing a UI queue.
pub trait VideoSource: Send + Sync {
    /// Select the due frame for this tile at the repaint timestamp.
    fn prepare(&self, peer: &str, now: std::time::Instant) -> Option<std::time::Duration>;
    fn record_draw(&self, peer: &str, frame_id: u64);
    fn raster(&self, peer: &str) -> Option<RasterFrame>;
    #[cfg(windows)]
    fn open_scene(&self, hwnd: isize) -> Option<std::rc::Rc<dyn NativeScene>>;
    #[cfg(windows)]
    fn use_raster(&self, peer: &str);
}

#[cfg(windows)]
pub trait NativeScene {
    fn layer(&self) -> Box<dyn NativeLayer>;
    fn set_visible(&self, visible: bool);
}

#[cfg(windows)]
pub trait NativeLayer {
    /// Presents the newest native texture at logical window coordinates.
    fn paint(&mut self, peer: &str, bounds: TileBounds, occlusions: &[TileOcclusion], zoom: f32);
}

#[cfg(windows)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TileOcclusion {
    pub bounds: TileBounds,
    pub corner_radius: f32,
}

#[cfg(windows)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TileBounds {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}
