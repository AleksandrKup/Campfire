//! Static artwork is rasterized once. Only the light and snow layers move.

mod animation;
#[cfg(windows)]
mod motion;
mod winter;
use super::Clock;
use animation::Scene;
pub(in crate::main_window) use winter::{corner, over_tree, sky};

use iced::{
    ContentFit, Element, Length,
    widget::{container, image, stack},
};
use std::sync::LazyLock;
#[cfg(test)]
use std::time::Instant;
use tiny_skia::{FillRule, Paint, Path, PathBuilder, Pixmap, Transform};

type Rgb = [u8; 3];

const GOLD: Rgb = [255, 202, 102];
const SNOW: Rgb = [208, 242, 240];
const LIGHTS: [Rgb; 4] = [GOLD, [244, 99, 98], [112, 221, 193], [255, 234, 184]];

fn bulbs() -> impl Iterator<Item = (f32, f32, Rgb)> {
    (0..15).map(|index| {
        let fraction = ((index % 5) as f32 + 0.5) / 5.0;
        let left = (index as f32 + 0.5) * 16.0;
        let top = 1.5 + 24.0 * fraction * (1.0 - fraction);
        (left, top, LIGHTS[index % LIGHTS.len()])
    })
}

/// Occupies only the existing padding above the first navigation item.
pub(in crate::main_window) fn garland<'a, Message: 'a>(
    clock: impl Into<Clock>,
    schedule_redraw: bool,
) -> Element<'a, Message> {
    static LIGHT_STRAND: LazyLock<image::Handle> = LazyLock::new(|| {
        let mut art = Artwork::new(240, 12);
        for arch in [0.0, 80.0, 160.0] {
            let mut cord = PathBuilder::new();
            cord.move_to(arch, -1.0);
            cord.quad_to(arch + 40.0, 11.0, arch + 80.0, -1.0);
            cord.quad_to(arch + 40.0, 13.0, arch, -1.0);
            art.fill(cord.finish().unwrap(), [83, 125, 114], 220);
        }
        for (left, top, color) in bulbs() {
            art.light(left, top, 1.65, color);
        }
        super::image_from_pixmap(&art.0)
    });
    let strand = image(LIGHT_STRAND.clone())
        .width(Length::Fill)
        .height(12)
        .content_fit(ContentFit::Fill);
    Scene::Lights { schedule_redraw }.decorate(strand.into(), clock)
}

const SPRUCE_HEIGHT: u32 = 144;
pub(in crate::main_window) const TREE_HEIGHT: f32 = SPRUCE_HEIGHT as f32;

pub(in crate::main_window) fn rooms_height(room_count: usize) -> f32 {
    room_count as f32 * 48.0 + 40.0 + 24.0
}

pub(in crate::main_window) fn fits_below_rooms(height: f32, room_count: usize) -> bool {
    // Each 40 px room has 8 px spacing. Leave space for the add button and both margins.
    height >= rooms_height(room_count) + TREE_HEIGHT
}

pub(in crate::main_window) fn spruce<'a, Message: 'a>(
    clock: impl Into<Clock>,
) -> Element<'a, Message> {
    static TREE: LazyLock<image::Handle> = LazyLock::new(|| {
        let mut art = Artwork::new(64, SPRUCE_HEIGHT);
        art.pine(32., 41., 1.12);
        art.star(32., 41.);
        art.polygon(
            &[
                (0., 132.),
                (16., 125.),
                (46., 128.),
                (64., 123.),
                (64., 144.),
                (0., 144.),
            ],
            [39, 76, 80],
        );
        art.polygon(
            &[
                (0., 139.),
                (20., 134.),
                (39., 135.),
                (64., 129.),
                (64., 144.),
                (0., 144.),
            ],
            [67, 105, 107],
        );
        for (left, top, size, paper) in [
            (7., 114., 14., [191, 55, 66]),
            (41., 119., 11., [59, 131, 135]),
        ] {
            let right = left + size;
            let center = (left + right) * 0.5;
            art.polygon(
                &[
                    (left, top),
                    (right, top),
                    (right, top + size),
                    (left, top + size),
                ],
                paper,
            );
            art.polygon(
                &[
                    (center - 1., top),
                    (center + 1., top),
                    (center + 1., top + size),
                    (center - 1., top + size),
                ],
                GOLD,
            );
            art.polygon(
                &[
                    (left - 1., top),
                    (right + 1., top),
                    (right + 1., top + 2.),
                    (left - 1., top + 2.),
                ],
                GOLD,
            );
            for side in [-1., 1.] {
                art.polygon(
                    &[
                        (center, top),
                        (center + side * 4., top - 4.),
                        (center + side * 5., top - 1.),
                    ],
                    GOLD,
                );
            }
        }
        super::image_from_pixmap(&art.0)
    });
    Scene::Spruce.decorate(
        image(TREE.clone())
            .width(64)
            .height(SPRUCE_HEIGHT as f32)
            .into(),
        clock,
    )
}

/// Keep the animated fire separate from the cached scenery.
pub(in crate::main_window) fn clearing<'a, Message: 'a>(
    fire: Element<'a, Message>,
    clock: impl Into<Clock>,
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
        art.star(52., 19.);
        art.star(230., 23.);
        super::image_from_pixmap(&art.0)
    });
    stack![
        Scene::Clearing.decorate(image(FOREST.clone()).width(260).height(112).into(), clock),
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

    fn star(&mut self, left: f32, top: f32) {
        self.dot(left, top, 10., GOLD, 20);
        self.polygon(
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
        self.dot(left, top, 1.65, SNOW, 255);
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
        Event, Font, Rectangle, Size,
        advanced::{
            Layout, Shell, clipboard, layout,
            renderer::{self, Headless},
            widget::Tree,
        },
        mouse,
        widget::column,
        window,
    };

    fn render(clock: Option<Instant>, now: Instant) -> (Vec<u8>, window::RedrawRequest) {
        let content: Element<'_, _> = column![
            garland(clock, true),
            clearing(welcome_fire::view(None), clock),
            spruce(clock),
        ]
        .width(260)
        .into();

        render_with(content, now, Size::new(260, 268), software(), |layout| {
            assert_eq!(layout.children()[0].size(), Size::new(260., 12.));
            assert_eq!(layout.children()[1].size(), Size::new(260., 112.));
            assert_eq!(layout.children()[2].size(), Size::new(64., 144.));
        })
    }

    fn software() -> iced::Renderer {
        iced::Renderer::Secondary(iced_tiny_skia::Renderer::new(Font::DEFAULT, 16.into()))
    }

    fn paint(
        content: Element<'_, crate::main_window::Message>,
        now: Instant,
        size: Size<u32>,
    ) -> (Vec<u8>, window::RedrawRequest) {
        render_with(content, now, size, software(), |_| {})
    }

    fn render_with(
        mut content: Element<'_, crate::main_window::Message>,
        now: Instant,
        size: Size<u32>,
        mut renderer: iced::Renderer,
        check: impl FnOnce(&layout::Node),
    ) -> (Vec<u8>, window::RedrawRequest) {
        let theme = appearance::theme(Appearance {
            theme: ThemeChoice::NewYear,
            ..Default::default()
        });
        let mut tree = Tree::new(content.as_widget());
        let viewport = Rectangle::with_size(Size::new(size.width as f32, size.height as f32));
        let layout = content.as_widget_mut().layout(
            &mut tree,
            &renderer,
            &layout::Limits::new(Size::ZERO, viewport.size()),
        );
        check(&layout);
        let mut messages = Vec::new();
        let mut shell = Shell::new(&mut messages);
        content.as_widget_mut().update(
            &mut tree,
            &Event::Window(window::Event::RedrawRequested(now)),
            Layout::new(&layout),
            mouse::Cursor::Unavailable,
            &renderer,
            &mut clipboard::Null,
            &mut shell,
            &viewport,
        );
        let redraw = shell.redraw_request();
        assert!(messages.is_empty());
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
        (
            renderer.screenshot(size, 1.0, theme.palette().background),
            redraw,
        )
    }

    #[test]
    #[ignore = "Opt-in offscreen rendering on the native WGPU backend"]
    fn new_year_scenery_renders_on_the_gpu() {
        let renderer = pollster::block_on(<iced::Renderer as Headless>::new(
            Font::DEFAULT,
            16.into(),
            Some("wgpu"),
        ))
        .expect("GPU required");
        assert!(matches!(renderer, iced::Renderer::Primary(_)));
        let now = Instant::now();
        let size = Size::new(900, 680);
        let (image, redraw) = render_with(sky(Some(now)), now, size, renderer, |_| {});
        assert_eq!(redraw, window::RedrawRequest::Wait);
        let (pixels, _) = image.as_chunks::<4>();
        assert!(
            pixels
                .iter()
                .filter(|pixel| pixel[0] > 165 && pixel[1] < 123)
                .count()
                > 240,
            "red ornaments not visible"
        );
        assert!(
            pixels
                .iter()
                .filter(|pixel| pixel[0] > 206 && pixel[1] > 151)
                .count()
                > 300,
            "missing moon and lights"
        );
    }

    #[test]
    fn welcome_snow_and_rail_ornaments_are_still_without_motion_and_leave_the_text_clear() {
        use std::time::Duration;
        let start = Instant::now();
        let later = start + Duration::from_millis(940);
        let size = Size::new(768, 610);
        let background = |clock, now| {
            let (pixels, redraw) = paint(sky(clock), now, size);
            assert_eq!(redraw, window::RedrawRequest::Wait);
            pixels
        };
        let still = background(None, start);
        let moving = background(Some(start), later);
        assert_eq!(still, background(None, later));
        let stride = size.width as usize * 4;
        let changed = |rows: std::ops::Range<usize>, columns: std::ops::Range<usize>| {
            rows.map(|row| {
                let range = row * stride + columns.start * 4..row * stride + columns.end * 4;
                still[range.clone()]
                    .iter()
                    .zip(&moving[range])
                    .filter(|(a, b)| a != b)
                    .count()
            })
            .sum::<usize>()
        };
        assert_eq!(changed(190..420, 178..590), 0);
        assert!(changed(10..150, 10..210) > 150);
        assert!(changed(10..150, 560..760) > 150);
        assert!(changed(436..596, 545..717) > 30);
        let rail = |clock, now| paint(over_tree(clock), now, Size::new(64, 288)).0;
        assert_ne!(rail(Some(start), start), rail(Some(start), later));
        assert_eq!(rail(None, start), rail(None, later));
        for (width, animated) in [(48, false), (64, true)] {
            let frame = |now| paint(corner(Some(start)), now, Size::new(width, 58)).0;
            assert_eq!(frame(start) != frame(later), animated);
        }
        for (width, height) in [(280, 230), (450, 339), (640, 432)] {
            let (pixels, _) = paint(sky(Some(start)), later, Size::new(width, height));
            assert_eq!(pixels.len(), (width * height * 4) as usize);
        }
    }

    #[test]
    fn ornaments_render_around_the_fire_inside_the_original_vertical_space() {
        assert!(fits_below_rooms(500., 6));
        assert!(!fits_below_rooms(500., 7));
        let (pixels, redraw) = render(None, Instant::now());
        assert_eq!(redraw, window::RedrawRequest::Wait);
        let (rgba, _) = pixels.as_chunks::<4>();
        let (lines, _) = rgba.as_chunks::<260>();
        for (left, right, top, bottom) in [
            (0, 260, 0, 12),
            (0, 79, 12, 124),
            (90, 170, 12, 124),
            (181, 260, 12, 124),
            (0, 64, 124, 268),
        ] {
            assert!(
                lines[top..bottom].iter().any(|line| line[left..right]
                    .iter()
                    .any(|pixel| pixel[0] > 200 && pixel[1] > 125)),
                "missing lights or fire in columns {left}..{right}"
            );
        }
    }

    #[test]
    fn welcome_clock_advances_visible_decorations_without_rebuilding_the_room() {
        use std::time::Duration;
        let start = Instant::now();
        let size = Size::new(260, 160);
        let scene = |clock, now| {
            paint(
                column![
                    garland(clock, false),
                    clearing(welcome_fire::view(clock), clock)
                ]
                .into(),
                now,
                size,
            )
        };
        let (first, request) = scene(Some(start), start);
        assert_eq!(
            request,
            window::RedrawRequest::At(start + Duration::from_millis(33))
        );
        let next = start + Duration::from_millis(750);
        let (later, _) = scene(Some(start), next);
        let strand_end = 12 * 260 * 4;
        assert_ne!(first[..strand_end], later[..strand_end]);
        assert_ne!(first[strand_end..], later[strand_end..]);
        let (still, request) = scene(None, start);
        assert_eq!(request, window::RedrawRequest::Wait);
        assert_eq!(still, scene(None, next).0);
    }

    #[test]
    fn strand_snow_and_spruce_animate_without_application_messages() {
        use std::time::Duration;
        let start = Instant::now();
        let (first, redraw) = render(Some(start), start);
        assert_eq!(
            redraw,
            window::RedrawRequest::At(start + Duration::from_millis(50))
        );
        assert_eq!(
            first,
            render(Some(start), start + Duration::from_millis(35)).0
        );
        let (later, _) = render(Some(start), start + Duration::from_millis(740));
        for rows in [0..12, 12..124, 124..268] {
            let range = (rows.start * 260 * 4)..(rows.end * 260 * 4);
            assert!(
                first[range.clone()] != later[range],
                "animation stalled at {rows:?}"
            );
        }
    }
}
