//! Publish an overlay's final bounds before drawing the native video beneath it.

#[cfg(windows)]
use iced::advanced::{Widget, renderer, widget::Tree};
use iced::{
    Color, Element, Length, Padding,
    widget::{container, opaque, stack},
};
#[cfg(any(windows, test))]
use iced::{Rectangle, advanced::Layout};
#[cfg(windows)]
use std::cell::Cell;
#[cfg(any(windows, test))]
use std::{cell::RefCell, rc::Rc};

#[derive(Clone, Copy)]
pub(crate) enum OverlayPlacement {
    CenterModal,
    Center,
    Right,
    TopRight,
    ContextMenu(iced::Point),
}

const MODAL_SHADE: f32 = 0.64;

pub(super) fn overlay<'a, Message: 'a>(
    content: Element<'a, Message>,
    panel: Option<Element<'a, Message>>,
    placement: OverlayPlacement,
    #[cfg(windows)] registry: Registry,
) -> Element<'a, Message> {
    // Keep the base at child zero even when no panel is open. Removing the
    // entire wrapper would discard the chat's scroll and native canvas state.
    let mut layers = stack![content].width(Length::Fill).height(Length::Fill);
    if let Some(panel) = panel {
        let positioned = match placement {
            OverlayPlacement::CenterModal => opaque(
                container(panel)
                    .padding(16)
                    .center(Length::Fill)
                    .style(|_| container::background(Color::BLACK.scale_alpha(MODAL_SHADE))),
            ),
            OverlayPlacement::Center => opaque(container(panel).center(Length::Fill)),
            OverlayPlacement::Right => container(opaque(panel))
                .align_right(Length::Fill)
                .height(Length::Fill)
                .into(),
            OverlayPlacement::TopRight => container(opaque(panel))
                .align_right(Length::Fill)
                .padding(Padding::ZERO.top(70).horizontal(18))
                .into(),
            OverlayPlacement::ContextMenu(position) => {
                crate::main_window::context_menu::positioned(panel, position)
            }
        };
        layers = layers.push(positioned);
    }
    let content = layers.into();
    #[cfg(windows)]
    return Element::new(Occluded {
        content,
        registry,
        popups: super::popup::Cache::default(),
        shade: matches!(placement, OverlayPlacement::CenterModal),
        // These placements contain an appearance::dialog panel; the search
        // drawer is the sole square-edged panel. Share the actual style radius.
        corner_radius: match placement {
            OverlayPlacement::Right => 0.0,
            _ => crate::main_window::appearance::DIALOG_RADIUS,
        },
    });
    #[cfg(not(windows))]
    content
}

#[cfg(any(windows, test))]
#[derive(Clone, Default)]
pub(super) struct Registry {
    bounds: Rc<RefCell<Vec<Mask>>>,
    #[cfg(windows)]
    dimmed: Rc<Cell<bool>>,
    #[cfg(windows)]
    collecting_popups: Rc<Cell<bool>>,
}

#[cfg(any(windows, test))]
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Mask {
    bounds: Rectangle,
    corner_radius: f32,
}

#[cfg(any(windows, test))]
impl From<Rectangle> for Mask {
    fn from(bounds: Rectangle) -> Self {
        Self {
            bounds,
            corner_radius: 0.0,
        }
    }
}

#[cfg(windows)]
impl Mask {
    pub(super) fn native(self) -> campfire_application::live_video::TileOcclusion {
        use campfire_application::live_video::{TileBounds, TileOcclusion};
        TileOcclusion {
            bounds: TileBounds {
                x: self.bounds.x,
                y: self.bounds.y,
                width: self.bounds.width,
                height: self.bounds.height,
            },
            corner_radius: self.corner_radius,
        }
    }
}

#[cfg(any(windows, test))]
impl Registry {
    fn enter(&self, bounds: Option<Mask>) -> Scope {
        self.enter_many(bounds)
    }

    fn enter_many(&self, bounds: impl IntoIterator<Item = Mask>) -> Scope {
        let mut current = self.bounds.borrow_mut();
        let previous_count = current.len();
        current.extend(bounds);
        Scope {
            registry: self.clone(),
            previous_count,
        }
    }

    pub(super) fn with_bounds(&self, paint: impl FnOnce(&[Mask])) {
        paint(&self.bounds.borrow());
    }

    #[cfg(windows)]
    pub(super) fn decoration_regions(
        &self,
        area: Rectangle,
    ) -> (f32, Vec<campfire_application::live_video::TileBounds>) {
        use campfire_application::live_video::TileBounds;
        let mut visible = vec![area];
        for mask in self.bounds.borrow().iter() {
            if !mask.bounds.intersects(&area) {
                continue;
            }
            let mut pieces = Vec::new();
            for region in visible {
                let Some(hole) = region.intersection(&mask.bounds) else {
                    pieces.push(region);
                    continue;
                };
                // Disjoint rectangles: no double-bright seam at a panel corner.
                let mut add = |x, y, width, height| {
                    if width > 0. && height > 0. {
                        pieces.push(Rectangle {
                            x,
                            y,
                            width,
                            height,
                        });
                    }
                };
                add(region.x, region.y, region.width, hole.y - region.y);
                let below = hole.y + hole.height;
                add(
                    region.x,
                    below,
                    region.width,
                    region.y + region.height - below,
                );
                add(region.x, hole.y, hole.x - region.x, hole.height);
                let right = hole.x + hole.width;
                add(right, hole.y, region.x + region.width - right, hole.height);
            }
            visible = pieces;
        }
        let opacity = if self.dimmed.get() {
            1. - MODAL_SHADE
        } else {
            1.
        };
        (
            opacity,
            visible
                .into_iter()
                .map(|piece| TileBounds {
                    x: piece.x - area.x,
                    y: piece.y - area.y,
                    width: piece.width,
                    height: piece.height,
                })
                .collect(),
        )
    }

    #[cfg(windows)]
    fn discover_popups(&self) -> PopupDiscovery {
        PopupDiscovery {
            previous: self.collecting_popups.replace(true),
            active: self.collecting_popups.clone(),
        }
    }
}

#[cfg(windows)]
struct PopupDiscovery {
    previous: bool,
    active: Rc<Cell<bool>>,
}

#[cfg(windows)]
impl Drop for PopupDiscovery {
    fn drop(&mut self) {
        self.active.set(self.previous);
    }
}

#[cfg(any(windows, test))]
struct Scope {
    registry: Registry,
    previous_count: usize,
}

#[cfg(any(windows, test))]
impl Drop for Scope {
    fn drop(&mut self) {
        self.registry
            .bounds
            .borrow_mut()
            .truncate(self.previous_count);
    }
}

#[cfg(any(windows, test))]
fn panel_bounds(layout: Layout<'_>, viewport: &Rectangle, corner_radius: f32) -> Option<Mask> {
    // Both Container and the context-menu positioner have exactly one panel
    // child beneath the Stack. Opaque forwards layout without adding a node.
    let bounds = layout.children().nth(1)?.children().next()?.bounds();
    // Keep the original shape when clipped by a viewport. Rounding an
    // intersection would incorrectly create new corners at the clipped edge.
    bounds.intersection(viewport).map(|_| Mask {
        bounds,
        corner_radius,
    })
}

#[cfg(windows)]
struct Occluded<'a, Message> {
    content: Element<'a, Message>,
    registry: Registry,
    popups: super::popup::Cache,
    corner_radius: f32,
    shade: bool,
}

#[cfg(windows)]
impl<Message> Widget<Message, iced::Theme, iced::Renderer> for Occluded<'_, Message> {
    fn tag(&self) -> iced::advanced::widget::tree::Tag {
        self.content.as_widget().tag()
    }

    fn state(&self) -> iced::advanced::widget::tree::State {
        self.content.as_widget().state()
    }

    fn children(&self) -> Vec<Tree> {
        self.content.as_widget().children()
    }

    fn diff(&self, tree: &mut Tree) {
        self.popups.clear();
        self.content.as_widget().diff(tree);
    }

    fn size(&self) -> iced::Size<iced::Length> {
        self.content.as_widget().size()
    }

    fn size_hint(&self) -> iced::Size<iced::Length> {
        self.content.as_widget().size_hint()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &iced::Renderer,
        limits: &iced::advanced::layout::Limits,
    ) -> iced::advanced::layout::Node {
        self.content.as_widget_mut().layout(tree, renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn iced::advanced::widget::Operation,
    ) {
        self.content
            .as_widget_mut()
            .operate(tree, layout, renderer, operation);
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &iced::Event,
        layout: Layout<'_>,
        cursor: iced::mouse::Cursor,
        renderer: &iced::Renderer,
        clipboard: &mut dyn iced::advanced::Clipboard,
        shell: &mut iced::advanced::Shell<'_, Message>,
        viewport: &iced::Rectangle,
    ) {
        let redraw = matches!(
            event,
            iced::Event::Window(iced::window::Event::RedrawRequested(_))
        );
        let previous = self.registry.dimmed.get();
        let _scopes = redraw.then(|| {
            let mask = panel_bounds(layout, viewport, self.corner_radius);
            self.registry
                .dimmed
                .set(previous || self.shade && mask.is_some());
            (
                self.registry.enter(mask),
                self.popups.with_bounds(|bounds| {
                    self.registry
                        .enter_many(bounds.iter().copied().map(Mask::from))
                }),
            )
        });
        self.content.as_widget_mut().update(
            tree, event, layout, cursor, renderer, clipboard, shell, viewport,
        );
        self.registry.dimmed.set(previous);
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut iced::Renderer,
        theme: &iced::Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: iced::mouse::Cursor,
        viewport: &iced::Rectangle,
    ) {
        // All final positions, including parent alignment and padding, are now
        // known. Enter before the base draw; nested overlays add their masks.
        let _scope = self
            .registry
            .enter(panel_bounds(layout, viewport, self.corner_radius));
        let _popups = self.popups.with_bounds(|bounds| {
            self.registry
                .enter_many(bounds.iter().copied().map(Mask::from))
        });
        self.content
            .as_widget()
            .draw(tree, renderer, theme, style, layout, cursor, viewport);
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: iced::mouse::Cursor,
        viewport: &iced::Rectangle,
        renderer: &iced::Renderer,
    ) -> iced::mouse::Interaction {
        self.content
            .as_widget()
            .mouse_interaction(tree, layout, cursor, viewport, renderer)
    }

    fn overlay<'a>(
        &'a mut self,
        tree: &'a mut Tree,
        layout: Layout<'a>,
        renderer: &iced::Renderer,
        viewport: &iced::Rectangle,
        translation: iced::Vector,
    ) -> Option<iced::advanced::overlay::Element<'a, Message, iced::Theme, iced::Renderer>> {
        // Only the outer wrapper collects the descendant Group. Inner wrappers
        // still mask their own panels, but do not duplicate popup geometry.
        let discovery = self.registry.discover_popups();
        let popups = self.popups.clone();
        if discovery.previous {
            popups.clear();
        }
        let overlay =
            self.content
                .as_widget_mut()
                .overlay(tree, layout, renderer, viewport, translation);
        if discovery.previous {
            overlay
        } else {
            popups.wrap(overlay)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn modal_shades_the_outer_scene_and_never_draws_through_overlapping_panels() {
        let masks = Registry::default();
        let scene = Rectangle::new(Point::new(40., 20.), Size::new(140., 90.));
        let (_, initial) = masks.decoration_regions(scene);
        assert_eq!(initial.len(), 1);
        assert_eq!(initial[0].x, 0.);
        let first = Rectangle::new(Point::new(60., 40.), Size::new(40., 30.));
        let second = Rectangle::new(Point::new(70., 60.), Size::new(120., 70.));
        {
            let _guard = masks.enter_many([Mask::from(first), Mask::from(second)]);
            masks.dimmed.set(true);
            let (opacity, regions) = masks.decoration_regions(scene);
            assert_eq!(opacity, 1. - MODAL_SHADE);
            for y in 0..90 {
                for x in 0..140 {
                    let p = Point::new(x as f32 + 0.5, y as f32 + 0.5);
                    let window_point = Point::new(scene.x + p.x, scene.y + p.y);
                    let covered = first.contains(window_point) || second.contains(window_point);
                    let coverage = regions
                        .iter()
                        .filter(|b| {
                            p.x >= b.x && p.x < b.x + b.width && p.y >= b.y && p.y < b.y + b.height
                        })
                        .count();
                    assert_eq!(coverage, usize::from(!covered));
                }
            }
        }
        let _guard = masks.enter(Some(Mask::from(scene)));
        assert!(masks.decoration_regions(scene).1.is_empty());
    }

    use iced::{
        Point, Size,
        advanced::{Widget, layout::Node, renderer, widget::Tree},
    };

    #[test]
    fn positioned_panel_keeps_its_original_rounded_shape_at_viewport_edges() {
        let size = Size::new(800.0, 600.0);
        let panel = Node::new(Size::new(320.0, 240.0)).move_to(Point::new(240.0, 180.0));
        let layout = Node::with_children(
            size,
            vec![Node::new(size), Node::with_children(size, vec![panel])],
        );
        let viewport = Rectangle::new(Point::ORIGIN, size);
        let expected = Mask {
            bounds: Rectangle::new(Point::new(240.0, 180.0), Size::new(320.0, 240.0)),
            corner_radius: 16.0,
        };
        assert_eq!(
            panel_bounds(Layout::new(&layout), &viewport, 16.0),
            Some(expected),
        );
        let narrow_viewport = Rectangle::new(Point::new(300.0, 200.0), Size::new(100.0, 80.0));
        assert_eq!(
            panel_bounds(Layout::new(&layout), &narrow_viewport, 16.0),
            Some(expected)
        );
        assert_eq!(
            panel_bounds(
                Layout::new(&layout),
                &Rectangle::new(Point::ORIGIN, Size::new(10.0, 10.0)),
                16.0
            ),
            None
        );
        let empty_layout = Node::with_children(size, vec![Node::new(size)]);
        assert_eq!(
            panel_bounds(Layout::new(&empty_layout), &viewport, 16.0),
            None
        );
    }

    #[test]
    fn nested_and_detached_window_masks_do_not_leak_between_draws() {
        let registry = Registry::default();
        let detached_registry = registry.clone();
        let outer = Mask {
            bounds: Rectangle::new(Point::new(10.0, 20.0), Size::new(120.0, 80.0)),
            corner_radius: 16.0,
        };
        let inner = Mask::from(Rectangle::new(
            Point::new(30.0, 50.0),
            Size::new(40.0, 40.0),
        ));
        {
            let _outer = registry.enter(Some(outer));
            {
                let _inner = detached_registry.enter(Some(inner));
                registry.with_bounds(|bounds| assert_eq!(bounds, &[outer, inner]));
            }
            registry.with_bounds(|bounds| assert_eq!(bounds, &[outer]));
        }
        detached_registry.with_bounds(|bounds| assert!(bounds.is_empty()));
        let _empty = detached_registry.enter(None);
        registry.with_bounds(|bounds| assert!(bounds.is_empty()));
    }

    #[cfg(windows)]
    #[test]
    fn native_mask_preserves_the_dialog_shape() {
        let mask = Mask {
            bounds: Rectangle::new(Point::new(10.5, 20.5), Size::new(320.0, 240.0)),
            corner_radius: crate::main_window::appearance::DIALOG_RADIUS,
        };
        let native = mask.native();
        assert_eq!(
            native.corner_radius,
            crate::main_window::appearance::dialog(&iced::Theme::Dark)
                .border
                .radius
                .top_left
        );
        assert_eq!(native.bounds.x, mask.bounds.x);
        assert_eq!(native.bounds.y, mask.bounds.y);
        assert_eq!(native.bounds.width, mask.bounds.width);
        assert_eq!(native.bounds.height, mask.bounds.height);
    }

    struct Stateful;

    impl Widget<(), iced::Theme, iced::Renderer> for Stateful {
        fn tag(&self) -> iced::advanced::widget::tree::Tag {
            iced::advanced::widget::tree::Tag::of::<usize>()
        }

        fn state(&self) -> iced::advanced::widget::tree::State {
            iced::advanced::widget::tree::State::new(0usize)
        }

        fn size(&self) -> Size<Length> {
            Size::new(Length::Fill, Length::Fill)
        }

        fn layout(
            &mut self,
            _: &mut Tree,
            _: &iced::Renderer,
            limits: &iced::advanced::layout::Limits,
        ) -> Node {
            Node::new(limits.max())
        }

        fn draw(
            &self,
            _: &Tree,
            _: &mut iced::Renderer,
            _: &iced::Theme,
            _: &renderer::Style,
            _: Layout<'_>,
            _: iced::mouse::Cursor,
            _: &Rectangle,
        ) {
        }
    }

    #[test]
    fn opening_and_closing_an_overlay_preserves_the_base_widget_state() {
        let build = |open: bool| {
            overlay(
                Element::new(Stateful),
                open.then(|| iced::widget::space().width(320).height(240).into()),
                OverlayPlacement::CenterModal,
                #[cfg(windows)]
                Registry::default(),
            )
        };
        let initial = build(false);
        let mut tree = Tree::new(initial.as_widget());
        *tree.children[0].state.downcast_mut::<usize>() = 73;
        for open in [true, false, true, false] {
            let next = build(open);
            tree.diff(next.as_widget());
            assert_eq!(*tree.children[0].state.downcast_ref::<usize>(), 73);
        }
    }
}
