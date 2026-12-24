//! Paint small pieces of the canvas artwork once. The window compositor
//! moves them without invalidating the room, chat, video tiles or input.
use campfire_application::live_video::{
    TileBounds,
    motion::{self, Curve, DENSITY, Sprite},
};
use iced::{Color, Font, Rectangle, Renderer, Size, widget::canvas::Frame};
use iced_tiny_skia::graphics::{Viewport, geometry::Renderer as _};
use std::{
    rc::Rc,
    time::{Duration, Instant},
};

pub(in crate::main_window) type Target = crate::live_video::Composition;

#[derive(Default)]
pub(in crate::main_window) enum Layer<Kind> {
    #[default]
    Canvas,
    Resizing {
        size: Size,
        settled_at: Instant,
    },
    Composed {
        size: Size,
        scene: Rc<dyn campfire_application::live_video::NativeScene>,
        kind: Kind,
        regions: Vec<TileBounds>,
        handle: Option<Box<dyn motion::Layer>>,
    },
}

impl<Kind: PartialEq> Layer<Kind> {
    pub(in crate::main_window) fn update(
        &mut self,
        target: Option<&Target>,
        kind: Kind,
        bounds: Rectangle,
        now: Instant,
        paint: impl FnOnce() -> Vec<Sprite>,
    ) -> bool {
        let Some(target) = target.filter(|_| bounds.width >= 1. && bounds.height >= 1.) else {
            *self = Self::Canvas;
            return false;
        };
        // While resizing, keep drawing the original canvas instead of
        // allocating an entire set of composition surfaces at every size.
        let size = bounds.size();
        match self {
            Self::Composed { size: old, .. } | Self::Resizing { size: old, .. } if *old != size => {
                *self = Self::Resizing {
                    size,
                    settled_at: now + Duration::from_millis(120),
                };
                return false;
            }
            Self::Resizing { settled_at, .. } if now < *settled_at => return false,
            _ => {}
        }
        let (opacity, regions) = target.decoration_regions(bounds);
        let same = matches!(self, Self::Composed { scene, kind: previous, regions: old, .. }
            if Rc::ptr_eq(scene, &target.scene) && kind == *previous && regions == *old);
        if !same {
            let handle = if regions.is_empty() {
                None
            } else {
                let sprites = paint();
                target.scene.animate(&regions, &sprites)
            };
            *self = Self::Composed {
                size,
                scene: target.scene.clone(),
                kind,
                regions,
                handle,
            };
        }
        // Remember a failed upload too. Retrying every frame would burn
        // resources precisely on machines that need the canvas fallback.
        if let Self::Composed { handle, .. } = self
            && let Some(layer) = handle
        {
            let area = TileBounds {
                x: bounds.x,
                y: bounds.y,
                width: bounds.width,
                height: bounds.height,
            };
            if !layer.place(area, target.zoom, opacity) {
                *handle = None;
            }
        }
        self.active()
    }

    pub(in crate::main_window) fn active(&self) -> bool {
        matches!(self, Self::Composed { regions, handle, .. } if regions.is_empty() || handle.is_some())
    }
}

pub(in crate::main_window) fn sprite(
    size: Size,
    left: Curve,
    top: Curve,
    paint: impl FnOnce(&mut Frame),
) -> Sprite {
    let width = (size.width * DENSITY).ceil() as u32;
    let height = (size.height * DENSITY).ceil() as u32;
    let mut renderer = Renderer::Secondary(iced_tiny_skia::Renderer::new(Font::DEFAULT, 16.into()));
    let mut frame = Frame::new(&renderer, size);
    paint(&mut frame);
    renderer.draw_geometry(frame.into_geometry());
    let Renderer::Secondary(mut renderer) = renderer else {
        unreachable!()
    };
    // iced_tiny_skia paints premultiplied BGRA, matching the native surface.
    let mut image = tiny_skia::Pixmap::new(width, height).expect("fixed ornament dimensions");
    let mut mask = tiny_skia::Mask::new(width, height).expect("fixed ornament dimensions");
    renderer.draw(
        &mut image.as_mut(),
        &mut mask,
        &Viewport::with_physical_size(Size::new(width, height), DENSITY),
        &[Rectangle::with_size(size)],
        Color::TRANSPARENT,
    );
    Sprite {
        width,
        height,
        pixels: image.take(),
        left,
        top,
        opacity: Curve::Fixed(1.),
        transform: None,
    }
}

pub(in crate::main_window) fn wave(mean: f32, amplitude: f32, speed: f32, phase: f32) -> Curve {
    Curve::Sine {
        mean,
        amplitude,
        radians_per_second: speed,
        phase,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use campfire_application::live_video::{NativeLayer, NativeScene};
    use std::cell::Cell;

    struct TestScene {
        attempts: Cell<usize>,
        mounted: Rc<Cell<usize>>,
        enabled: bool,
    }

    struct Mounted(Rc<Cell<usize>>);

    impl motion::Layer for Mounted {
        fn place(&mut self, _: TileBounds, _: f32, _: f32) -> bool {
            true
        }
    }

    impl Drop for Mounted {
        fn drop(&mut self) {
            self.0.set(self.0.get() - 1);
        }
    }

    impl NativeScene for TestScene {
        fn layer(&self) -> Box<dyn NativeLayer> {
            unreachable!()
        }

        fn set_visible(&self, _: bool) {}

        fn animate(&self, _: &[TileBounds], sprites: &[Sprite]) -> Option<Box<dyn motion::Layer>> {
            self.attempts.set(self.attempts.get() + 1);
            let red = &sprites[0].pixels[..4];
            assert_eq!(red[..2], [0, 0]);
            assert_eq!(red[2], red[3]);
            assert!(red[3].abs_diff(128) <= 1);
            for sprite in sprites {
                assert_eq!(
                    sprite.pixels.len(),
                    (sprite.width * sprite.height * 4) as usize
                );
                let (pixels, remainder) = sprite.pixels.as_chunks::<4>();
                assert!(remainder.is_empty());
                assert!(pixels.iter().any(|pixel| pixel[3] > 0));
                assert!(
                    pixels
                        .iter()
                        .all(|pixel| pixel[..3].iter().all(|channel| *channel <= pixel[3]))
                );
            }
            if !self.enabled {
                return None;
            }
            self.mounted.set(self.mounted.get() + 1);
            Some(Box::new(Mounted(self.mounted.clone())))
        }
    }

    fn sprite_for_test() -> Vec<Sprite> {
        vec![sprite(
            Size::new(8., 8.),
            Curve::Fixed(0.),
            Curve::Fixed(0.),
            |frame| {
                frame.fill_rectangle(
                    iced::Point::ORIGIN,
                    Size::new(8., 8.),
                    Color::from_rgba8(255, 0, 0, 0.5),
                );
            },
        )]
    }

    #[test]
    fn unchanged_layout_keeps_one_layer_and_failure_is_not_retried_on_every_frame() {
        for enabled in [true, false] {
            let scene = Rc::new(TestScene {
                attempts: Cell::new(0),
                mounted: Rc::new(Cell::new(0)),
                enabled,
            });
            let mut layer = Layer::default();
            let kind = ();
            let now = Instant::now();
            let paint = sprite_for_test;
            let target = Target::for_test(scene.clone());
            let mut area = Rectangle::with_size(Size::new(64., 144.));
            for _ in 0..120 {
                assert_eq!(layer.update(Some(&target), kind, area, now, paint), enabled);
            }
            assert_eq!(scene.attempts.get(), 1);
            assert_eq!(scene.mounted.get(), usize::from(enabled));
            area.x += 8.;
            layer.update(Some(&target), kind, area, now, paint);
            assert_eq!(
                scene.attempts.get(),
                1,
                "moving the window does not reupload sprites"
            );
            for n in 1..=90 {
                area.height += 4.;
                assert!(!layer.update(
                    Some(&target),
                    kind,
                    area,
                    now + Duration::from_millis(n * 10),
                    || unreachable!()
                ));
            }
            assert_eq!(scene.attempts.get(), 1);
            assert_eq!(scene.mounted.get(), 0);
            layer.update(
                Some(&target),
                kind,
                area,
                now + Duration::from_secs(2),
                paint,
            );
            assert_eq!(scene.attempts.get(), 2);
            assert_eq!(scene.mounted.get(), usize::from(enabled));
            assert!(!layer.update(None, kind, area, now, || unreachable!()));
            assert_eq!(scene.mounted.get(), 0);
        }
    }
}
