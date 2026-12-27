//! Cutouts in video texture coordinates. All of them are cleared in the same
//! back buffer as the picture; no DirectComposition subtree per control.
use campfire_application::live_video::{TileBounds, TileOcclusion};
use windows::Win32::Foundation::RECT;

#[derive(Clone, Copy, PartialEq)]
pub(super) struct Geometry {
    pub(super) x: f32,
    pub(super) y: f32,
    pub(super) scale: f32,
    width: u32,
    height: u32,
}

impl Geometry {
    pub(super) fn fitted(bounds: TileBounds, pixels: f32, width: u32, height: u32) -> Self {
        let fit = (bounds.width / width as f32).min(bounds.height / height as f32);
        Self {
            x: (bounds.x + (bounds.width - width as f32 * fit) * 0.5) * pixels,
            y: (bounds.y + (bounds.height - height as f32 * fit) * 0.5) * pixels,
            scale: fit * pixels,
            width,
            height,
        }
    }

    pub(super) fn cutouts(self, occlusions: &[TileOcclusion], pixels: f32) -> Vec<RECT> {
        let mut holes = Vec::new();
        if self.scale <= 0.0 {
            return holes;
        }
        for item in occlusions {
            let bounds = item.bounds;
            let area = Edges {
                left: bounds.x * pixels,
                top: bounds.y * pixels,
                right: (bounds.x + bounds.width) * pixels,
                bottom: (bounds.y + bounds.height) * pixels,
            };
            if item.corner_radius > 0.0 {
                let inside = Edges {
                    left: area.left.ceil(),
                    top: area.top.ceil(),
                    right: area.right.floor(),
                    bottom: area.bottom.floor(),
                };
                for band in inside.rounded_interior(item.corner_radius * pixels) {
                    self.project(band, &mut holes);
                }
            } else {
                self.project(
                    Edges {
                        left: area.left.floor(),
                        top: area.top.floor(),
                        right: area.right.ceil(),
                        bottom: area.bottom.ceil(),
                    },
                    &mut holes,
                );
            }
        }
        holes
    }

    // Adjacent bands share a rounded edge. Never punch a hole for a tooltip
    // in the letterbox or on another stream.
    fn project(self, area: Edges, holes: &mut Vec<RECT>) {
        let horizontal =
            |edge: f32| (((edge - self.x) / self.scale).round() as i32).clamp(0, self.width as i32);
        let vertical = |edge: f32| {
            (((edge - self.y) / self.scale).round() as i32).clamp(0, self.height as i32)
        };
        let rect = RECT {
            left: horizontal(area.left),
            top: vertical(area.top),
            right: horizontal(area.right),
            bottom: vertical(area.bottom),
        };
        if rect.left < rect.right && rect.top < rect.bottom {
            holes.push(rect);
        }
    }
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
    /// number of bands avoids adding a rectangle per pixel at high DPI.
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
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mask(x: f32, y: f32, width: f32, height: f32, corner_radius: f32) -> TileOcclusion {
        TileOcclusion {
            bounds: TileBounds {
                x,
                y,
                width,
                height,
            },
            corner_radius,
        }
    }

    #[test]
    fn resizing_the_tile_reprojects_full_coverage_at_each_scale() {
        let panel = [mask(0., 0., 664., 384., 9.)];
        let small = mask(12., 12., 640., 360., 0.).bounds;
        let large = mask(12., 12., 1280., 720., 0.).bounds;
        let full = RECT {
            left: 0,
            top: 0,
            right: 3840,
            bottom: 2160,
        };
        for pixels in [1., 1.25, 2.] {
            let projected =
                |tile| Geometry::fitted(tile, pixels, 3840, 2160).cutouts(&panel, pixels);
            assert!(projected(small).contains(&full));
            let partial = projected(large);
            assert!(!partial.is_empty() && !partial.contains(&full));
        }
    }

    #[test]
    fn rounded_control_cutout_preserves_corners_without_overlapping_video_regions() {
        let tile = mask(0., 0., 200., 100., 0.).bounds;
        let fitted = Geometry::fitted(tile, 1., 200, 100);
        let holes = fitted.cutouts(&[mask(40., 30., 120., 34., 9.)], 1.);
        assert!(holes.len() <= 17);
        let count = |x, y| {
            holes
                .iter()
                .filter(|area| {
                    (area.left..area.right).contains(&x) && (area.top..area.bottom).contains(&y)
                })
                .count()
        };
        assert_eq!(count(40, 30), 0);
        assert_eq!(count(100, 30), 1);
        assert_eq!(count(41, 47), 1);
        for y in 0..100 {
            for x in 0..200 {
                assert!(count(x, y) <= 1, "overlap at {x},{y}");
            }
        }
    }

    #[test]
    fn off_tile_popups_do_not_touch_the_stream_and_partial_popups_stay_in_bounds() {
        let tile = mask(10., 20., 800., 600., 0.).bounds;
        for pixels in [0.75, 1., 1.25, 1.5, 2.] {
            let fitted = Geometry::fitted(tile, pixels, 3840, 2160);
            let outside = [mask(5., 30., 300., 40., 0.), mask(818., 300., 40., 40., 9.)];
            assert!(fitted.cutouts(&outside, pixels).is_empty());
            let holes = fitted.cutouts(&[mask(410., 320., 600., 400., 0.)], pixels);
            assert_eq!(holes.len(), 1);
            let hole = holes[0];
            assert_eq!((hole.right, hole.bottom), (3840, 2160));
            assert!((hole.left - 1920).abs() <= 4 && (hole.top - 1080).abs() <= 4);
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
