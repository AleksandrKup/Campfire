use super::{Icon, IconDrawing, Surface};
use iced::{
    Color, Size,
    advanced::graphics::geometry::path::lyon_path,
    widget::{canvas, image},
};
use std::{
    collections::HashMap,
    sync::{Mutex, OnceLock},
};
use tiny_skia::{FillRule, Paint, PathBuilder, Pixmap, Transform};

const PIXELS: u32 = 88;
type Icons = HashMap<(Icon, [u8; 4]), image::Handle>;

/// Keep small icons visible on software OpenGL, which can omit canvas meshes.
pub(super) fn handle(drawing: IconDrawing) -> image::Handle {
    static ICONS: OnceLock<Mutex<Icons>> = OnceLock::new();
    ICONS
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .expect("icon cache lock")
        .entry((drawing.kind, drawing.color.into_rgba8()))
        .or_insert_with(|| {
            let mut raster = Raster {
                pixels: Pixmap::new(PIXELS, PIXELS).expect("fixed icon dimensions"),
                color: drawing.color,
            };
            drawing.paint(&mut raster, Size::new(PIXELS as f32, PIXELS as f32));
            let rgba: Vec<u8> = raster
                .pixels
                .pixels()
                .iter()
                .flat_map(|pixel| {
                    let color = pixel.demultiply();
                    [color.red(), color.green(), color.blue(), color.alpha()]
                })
                .collect();
            image::Handle::from_rgba(PIXELS, PIXELS, rgba)
        })
        .clone()
}

struct Raster {
    pixels: Pixmap,
    color: Color,
}

impl Surface for Raster {
    fn stroke(&mut self, path: &canvas::Path, style: canvas::Stroke<'_>) {
        if let Some(path) = raster_path(path) {
            self.pixels.stroke_path(
                &path,
                &paint(self.color),
                &tiny_skia::Stroke {
                    width: style.width,
                    line_cap: tiny_skia::LineCap::Round,
                    line_join: tiny_skia::LineJoin::Round,
                    ..Default::default()
                },
                Transform::identity(),
                None,
            );
        }
    }

    fn fill(&mut self, path: &canvas::Path, color: Color) {
        if let Some(path) = raster_path(path) {
            self.pixels.fill_path(
                &path,
                &paint(color),
                FillRule::Winding,
                Transform::identity(),
                None,
            );
        }
    }
}

fn paint(color: Color) -> Paint<'static> {
    let [red, green, blue, alpha] = color.into_rgba8();
    let mut paint = Paint::default();
    paint.set_color_rgba8(red, green, blue, alpha);
    paint
}

fn raster_path(path: &canvas::Path) -> Option<tiny_skia::Path> {
    let mut builder = PathBuilder::new();
    for event in path.raw() {
        match event {
            lyon_path::Event::Begin { at } => builder.move_to(at.x, at.y),
            lyon_path::Event::Line { to, .. } => builder.line_to(to.x, to.y),
            lyon_path::Event::Quadratic { ctrl, to, .. } => {
                builder.quad_to(ctrl.x, ctrl.y, to.x, to.y)
            }
            lyon_path::Event::Cubic {
                ctrl1, ctrl2, to, ..
            } => {
                builder.cubic_to(ctrl1.x, ctrl1.y, ctrl2.x, ctrl2.y, to.x, to.y);
            }
            lyon_path::Event::End { close: true, .. } => builder.close(),
            lyon_path::Event::End { .. } => {}
        }
    }
    builder.finish()
}
