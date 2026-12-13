//! Static ornaments. Rasterize once at high DPI for both Iced renderers.

use iced::{
    ContentFit, Element, Length,
    widget::{container, image, stack},
};
use std::sync::LazyLock;
use tiny_skia::{FillRule, Paint, Path, PathBuilder, Pixmap, Transform};

type Rgb = [u8; 3];
const GOLD: Rgb = [255, 202, 102];
const SNOW: Rgb = [208, 242, 240];
const LIGHTS: [Rgb; 4] = [GOLD, [244, 99, 98], [112, 221, 193], [255, 234, 184]];

/// Occupies only the existing padding above the first navigation item.
pub(in crate::main_window) fn garland<'a, Message: 'a>() -> Element<'a, Message> {
    static LIGHT_STRAND: LazyLock<image::Handle> = LazyLock::new(|| {
        let mut art = Artwork::new(240, 12);
        for (section, arch) in [0.0, 80.0, 160.0].into_iter().enumerate() {
            let mut cord = PathBuilder::new();
            cord.move_to(arch, -1.0);
            cord.quad_to(arch + 40.0, 11.0, arch + 80.0, -1.0);
            cord.quad_to(arch + 40.0, 13.0, arch, -1.0);
            art.fill(cord.finish().unwrap(), [83, 125, 114], 220);
            for index in 0..5 {
                let fraction = (index as f32 + 0.5) / 5.0;
                let left = arch + fraction * 80.0;
                let top = 1.5 + 24.0 * fraction * (1.0 - fraction);
                let color = LIGHTS[(index + section) % LIGHTS.len()];
                art.light(left, top, 1.65, color);
            }
        }
        super::image_from_pixmap(&art.0)
    });
    image(LIGHT_STRAND.clone())
        .width(Length::Fill)
        .height(12)
        .content_fit(ContentFit::Fill)
        .into()
}

/// Keep the animated fire separate from the cached scenery.
pub(in crate::main_window) fn clearing<'a, Message: 'a>(
    fire: Element<'a, Message>,
) -> Element<'a, Message> {
    static FOREST: LazyLock<image::Handle> = LazyLock::new(|| {
        let mut art = Artwork::new(260, 112);
        for (left, top) in [
            (12., 44.),
            (24., 13.),
            (66., 31.),
            (92., 12.),
            (109., 32.),
            (151., 10.),
            (173., 27.),
            (202., 14.),
            (242., 29.),
            (248., 55.),
        ] {
            art.dot(left, top, 1.25, SNOW, 194);
        }
        art.pine(25., 45., 0.64);
        art.pine(52., 19., 1.);
        art.pine(206., 36., 0.77);
        art.pine(230., 23., 0.95);
        for (left, top) in [(52., 19.), (230., 23.)] {
            art.dot(left, top, 10., GOLD, 20);
            art.polygon(
                &[
                    (left, top - 7.),
                    (left + 2., top - 2.),
                    (left + 6., top),
                    (left + 2., top + 2.),
                    (left, top + 7.),
                    (left - 2., top + 2.),
                    (left - 6., top),
                    (left - 2., top - 2.),
                ],
                GOLD,
            );
            art.dot(left, top, 1.65, SNOW, 255);
        }
        super::image_from_pixmap(&art.0)
    });
    stack![
        image(FOREST.clone()).width(260).height(112),
        container(fire).center_x(Length::Fill),
    ]
    .into()
}

struct Artwork(Pixmap);

impl Artwork {
    const SCALE: u32 = 3;

    fn new(width: u32, height: u32) -> Self {
        Self(Pixmap::new(width * Self::SCALE, height * Self::SCALE).expect("fixed ornament size"))
    }

    fn fill(&mut self, path: Path, [red, green, blue]: Rgb, alpha: u8) {
        let mut paint = Paint::default();
        paint.set_color_rgba8(red, green, blue, alpha);
        let scale = Self::SCALE as f32;
        self.0.fill_path(
            &path,
            &paint,
            FillRule::Winding,
            Transform::from_scale(scale, scale),
            None,
        );
    }

    fn polygon(&mut self, points: &[(f32, f32)], color: Rgb) {
        let mut shape = PathBuilder::new();
        shape.move_to(points[0].0, points[0].1);
        for &(left, top) in &points[1..] {
            shape.line_to(left, top);
        }
        shape.close();
        self.fill(shape.finish().unwrap(), color, 255);
    }

    fn dot(&mut self, left: f32, top: f32, radius: f32, color: Rgb, alpha: u8) {
        self.fill(
            PathBuilder::from_circle(left, top, radius).unwrap(),
            color,
            alpha,
        );
    }

    fn light(&mut self, left: f32, top: f32, radius: f32, color: Rgb) {
        self.dot(left, top, radius * 2.6, color, 26);
        self.dot(left, top, radius * 1.6, color, 46);
        self.dot(left, top, radius, color, 255);
        self.dot(left - 0.3, top - 0.4, radius * 0.45, [255; 3], 178);
    }

    fn pine(&mut self, center: f32, top: f32, scale: f32) {
        let point = |offset: f32, height: f32| (center + offset * scale, top + height * scale);
        self.polygon(
            &[
                point(-3., 66.),
                point(3., 66.),
                point(3., 80.),
                point(-3., 80.),
            ],
            [144, 90, 60],
        );
        for (height, half_width, green) in [
            (72., 26., [24, 93, 82]),
            (54., 21., [30, 120, 95]),
            (35., 16., [49, 146, 111]),
        ] {
            self.polygon(
                &[
                    point(0., height - 33.),
                    point(half_width, height),
                    point(0., height - 4.),
                    point(-half_width, height),
                ],
                green,
            );
            self.polygon(
                &[
                    point(0., height - 33.),
                    point(half_width * 0.52, height - 16.),
                    point(2., height - 21.),
                    point(-2., height - 17.),
                    point(-half_width * 0.5, height - 16.),
                ],
                SNOW,
            );
        }
        for (index, (offset, height)) in [
            (-5., 25.),
            (9., 43.),
            (-9., 46.),
            (-14., 62.),
            (4., 58.),
            (15., 65.),
        ]
        .into_iter()
        .enumerate()
        {
            let (left, top) = point(offset, height);
            self.light(left, top, 2.1 * scale, LIGHTS[index % LIGHTS.len()]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::main_window::{appearance, welcome_fire};
    use campfire_application::profile::preferences::{Appearance, ThemeChoice};
    use iced::{
        Font, Rectangle, Size,
        advanced::{
            Layout, layout,
            renderer::{self, Headless},
            widget::Tree,
        },
        mouse,
        widget::column,
    };

    #[test]
    fn ornaments_render_around_the_fire_inside_the_original_vertical_space() {
        let theme = appearance::theme(Appearance {
            theme: ThemeChoice::NewYear,
            ..Default::default()
        });
        let mut content: Element<'_, _> = column![garland(), clearing(welcome_fire::view(0.0))]
            .width(260)
            .into();
        let mut renderer =
            iced::Renderer::Secondary(iced_tiny_skia::Renderer::new(Font::DEFAULT, 16.into()));
        let mut tree = Tree::new(content.as_widget());
        let viewport = Rectangle::with_size(Size::new(260., 124.));
        let layout = content.as_widget_mut().layout(
            &mut tree,
            &renderer,
            &layout::Limits::new(Size::ZERO, viewport.size()),
        );
        assert_eq!(layout.children()[0].size(), Size::new(260., 12.));
        assert_eq!(layout.children()[1].size(), Size::new(260., 112.));
        content.as_widget().draw(
            &tree,
            &mut renderer,
            &theme,
            &renderer::Style {
                text_color: appearance::TEXT,
            },
            Layout::new(&layout),
            mouse::Cursor::Unavailable,
            &viewport,
        );
        let iced::Renderer::Secondary(renderer) = &mut renderer else {
            unreachable!()
        };
        let pixels = renderer.screenshot(Size::new(260, 124), 1.0, theme.palette().background);
        for (left, right, top, bottom) in [
            (0, 260, 0, 12),
            (0, 79, 12, 124),
            (90, 170, 12, 124),
            (181, 260, 12, 124),
        ] {
            assert!(
                pixels
                    .chunks_exact(260 * 4)
                    .take(bottom)
                    .skip(top)
                    .any(|line| line[left * 4..right * 4]
                        .chunks_exact(4)
                        .any(|pixel| pixel[0] > 200 && pixel[1] > 125)),
                "missing lights or fire in columns {left}..{right}"
            );
        }
    }
}
