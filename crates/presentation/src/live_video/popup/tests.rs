// Use the software renderer so widget behavior is checked in release builds too.
use super::Cache;
use iced::{
    Element, Event, Point, Rectangle, Size, Theme, Vector,
    advanced::{Layout, Shell, clipboard, layout, overlay, widget::Tree},
    mouse,
    widget::{Tooltip, pick_list, space, tooltip},
};

type TestElement = Element<'static, (), Theme, iced_tiny_skia::Renderer>;

fn renderer() -> iced_tiny_skia::Renderer {
    iced_tiny_skia::Renderer::new(iced::Font::DEFAULT, 16.into())
}

fn viewport() -> Rectangle {
    Rectangle::with_size(Size::new(800.0, 600.0))
}

fn tooltip_widget() -> TestElement {
    Tooltip::new(
        space().width(28).height(28),
        // A fixed-size label keeps the test independent of font measurement.
        space().width(240).height(32),
        tooltip::Position::Top,
    )
    .padding(5)
    .into()
}

fn pick_list_widget() -> TestElement {
    pick_list(["First", "Second", "Third"], Some("First"), |_| ())
        .width(180)
        .into()
}

fn layout_widget(widget: &mut TestElement, tree: &mut Tree, position: Point) -> layout::Node {
    widget
        .as_widget_mut()
        .layout(
            tree,
            &renderer(),
            &layout::Limits::new(Size::ZERO, viewport().size()),
        )
        .move_to(position)
}

fn dispatch(
    widget: &mut TestElement,
    tree: &mut Tree,
    node: &layout::Node,
    event: Event,
    cursor: mouse::Cursor,
) {
    let mut messages = Vec::new();
    widget.as_widget_mut().update(
        tree,
        &event,
        Layout::new(node),
        cursor,
        &renderer(),
        &mut clipboard::Null,
        &mut Shell::new(&mut messages),
        &viewport(),
    );
}

fn widget_overlay<'a>(
    widget: &'a mut TestElement,
    tree: &'a mut Tree,
    node: &'a layout::Node,
) -> Option<overlay::Element<'a, (), Theme, iced_tiny_skia::Renderer>> {
    widget.as_widget_mut().overlay(
        tree,
        Layout::new(node),
        &renderer(),
        &viewport(),
        Vector::ZERO,
    )
}

fn snapshot(cache: &Cache) -> Vec<Rectangle> {
    let mut result = Vec::new();
    cache.with_bounds(|bounds| result.extend_from_slice(bounds));
    result
}

#[test]
fn real_tooltip_masks_its_padded_popup_without_masking_the_group_viewport() {
    let cache = Cache::default();
    let mut widget = tooltip_widget();
    let mut tree = Tree::new(widget.as_widget());
    let node = layout_widget(&mut widget, &mut tree, Point::new(300.0, 240.0));
    let cursor = Point::new(310.0, 250.0);
    dispatch(
        &mut widget,
        &mut tree,
        &node,
        Event::Mouse(mouse::Event::CursorMoved { position: cursor }),
        mouse::Cursor::Available(cursor),
    );

    {
        let mut popup = cache
            .wrap(widget_overlay(&mut widget, &mut tree, &node))
            .expect("hovering opens the actual Iced tooltip");
        let popup_node = popup
            .as_overlay_mut()
            .layout(&renderer(), viewport().size());
        assert_eq!(popup_node.bounds(), viewport());
        let expected = Rectangle::new(Point::new(189.0, 198.0), Size::new(250.0, 42.0));
        assert_eq!(popup_node.children()[0].bounds(), expected);
        assert_eq!(snapshot(&cache), vec![expected]);
    }

    // UserInterface::draw recreates overlays after drawing the base, without
    // calling layout again. This must not discard the snapshot for next draw.
    let previous = snapshot(&cache);
    assert!(
        cache
            .wrap(widget_overlay(&mut widget, &mut tree, &node))
            .is_some()
    );
    assert_eq!(snapshot(&cache), previous);

    dispatch(
        &mut widget,
        &mut tree,
        &node,
        Event::Mouse(mouse::Event::CursorMoved {
            position: Point::ORIGIN,
        }),
        mouse::Cursor::Unavailable,
    );
    assert!(
        cache
            .wrap(widget_overlay(&mut widget, &mut tree, &node))
            .is_none()
    );
    assert!(snapshot(&cache).is_empty());
}

#[test]
fn real_pick_list_keeps_selection_events_and_removes_its_mask_after_selection() {
    let cache = Cache::default();
    let mut widget = pick_list_widget();
    let mut tree = Tree::new(widget.as_widget());
    let node = layout_widget(&mut widget, &mut tree, Point::new(360.0, 260.0));
    dispatch(
        &mut widget,
        &mut tree,
        &node,
        Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
        mouse::Cursor::Available(node.bounds().center()),
    );

    let mut messages = Vec::new();
    {
        let mut popup = cache
            .wrap(widget_overlay(&mut widget, &mut tree, &node))
            .expect("clicking opens the actual Iced pick-list menu");
        let popup_node = popup
            .as_overlay_mut()
            .layout(&renderer(), viewport().size());
        let bounds = popup_node.bounds();
        assert_eq!(bounds.x, node.bounds().x);
        assert_eq!(bounds.y, node.bounds().y + node.bounds().height);
        assert_eq!(bounds.width, 180.0);
        assert!(bounds.height > node.bounds().height);
        assert_eq!(snapshot(&cache), vec![bounds]);

        let cursor = Point::new(bounds.x + 8.0, bounds.y + 8.0);
        for event in [
            Event::Mouse(mouse::Event::CursorMoved { position: cursor }),
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
        ] {
            popup.as_overlay_mut().update(
                &event,
                Layout::new(&popup_node),
                mouse::Cursor::Available(cursor),
                &renderer(),
                &mut clipboard::Null,
                &mut Shell::new(&mut messages),
            );
        }
    }
    assert_eq!(messages, vec![()]);
    assert!(
        cache
            .wrap(widget_overlay(&mut widget, &mut tree, &node))
            .is_none()
    );
    assert!(snapshot(&cache).is_empty());
}

#[test]
fn nested_real_tooltip_and_pick_list_groups_preserve_separate_popup_bounds() {
    let cache = Cache::default();
    let other_window = Cache::default();
    let mut tooltip = tooltip_widget();
    let mut tooltip_tree = Tree::new(tooltip.as_widget());
    let tooltip_node = layout_widget(&mut tooltip, &mut tooltip_tree, Point::new(300.0, 240.0));
    let tooltip_cursor = tooltip_node.bounds().center();
    dispatch(
        &mut tooltip,
        &mut tooltip_tree,
        &tooltip_node,
        Event::Mouse(mouse::Event::CursorMoved {
            position: tooltip_cursor,
        }),
        mouse::Cursor::Available(tooltip_cursor),
    );
    let mut pick_list = pick_list_widget();
    let mut pick_list_tree = Tree::new(pick_list.as_widget());
    let pick_list_node = layout_widget(
        &mut pick_list,
        &mut pick_list_tree,
        Point::new(500.0, 340.0),
    );
    dispatch(
        &mut pick_list,
        &mut pick_list_tree,
        &pick_list_node,
        Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
        mouse::Cursor::Available(pick_list_node.bounds().center()),
    );

    let remaining_bounds = {
        let mut tooltip_overlay =
            widget_overlay(&mut tooltip, &mut tooltip_tree, &tooltip_node).unwrap();
        let tooltip_layout = tooltip_overlay
            .as_overlay_mut()
            .layout(&renderer(), viewport().size());
        let tooltip_bounds = tooltip_layout.children()[0].bounds();
        let mut pick_list_overlay =
            widget_overlay(&mut pick_list, &mut pick_list_tree, &pick_list_node).unwrap();
        let pick_list_bounds = pick_list_overlay
            .as_overlay_mut()
            .layout(&renderer(), viewport().size())
            .bounds();
        let group = overlay::Group::with_children(vec![
            tooltip_overlay,
            overlay::Group::with_children(vec![pick_list_overlay]).overlay(),
        ])
        .overlay();
        let mut popup = cache.wrap(Some(group)).unwrap();
        popup
            .as_overlay_mut()
            .layout(&renderer(), viewport().size());
        let actual = snapshot(&cache);
        assert_eq!(actual.len(), 2);
        assert!(actual.contains(&tooltip_bounds));
        assert!(actual.contains(&pick_list_bounds));
        assert!(!actual.contains(&viewport()));
        assert!(snapshot(&other_window).is_empty());
        pick_list_bounds
    };

    dispatch(
        &mut tooltip,
        &mut tooltip_tree,
        &tooltip_node,
        Event::Mouse(mouse::Event::CursorMoved {
            position: Point::ORIGIN,
        }),
        mouse::Cursor::Unavailable,
    );
    assert!(widget_overlay(&mut tooltip, &mut tooltip_tree, &tooltip_node).is_none());
    {
        let pick_list_overlay =
            widget_overlay(&mut pick_list, &mut pick_list_tree, &pick_list_node).unwrap();
        let group = overlay::Group::with_children(vec![pick_list_overlay]).overlay();
        let mut popup = cache.wrap(Some(group)).unwrap();
        popup
            .as_overlay_mut()
            .layout(&renderer(), viewport().size());
    }
    assert_eq!(snapshot(&cache), vec![remaining_bounds]);

    dispatch(
        &mut pick_list,
        &mut pick_list_tree,
        &pick_list_node,
        Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
        mouse::Cursor::Unavailable,
    );
    assert!(
        cache
            .wrap(widget_overlay(
                &mut pick_list,
                &mut pick_list_tree,
                &pick_list_node,
            ))
            .is_none()
    );
    assert!(snapshot(&cache).is_empty());
}

#[test]
fn fullscreen_leaf_and_excessive_group_depth_conservatively_cover_the_viewport() {
    let cache = Cache::default();
    let leaf = layout::Node::new(viewport().size());
    cache.record(Layout::new(&leaf), viewport(), true);
    assert_eq!(snapshot(&cache), vec![viewport()]);

    cache.clear();
    let mut nested = layout::Node::new(Size::new(120.0, 40.0)).move_to(Point::new(300.0, 200.0));
    for _ in 0..40 {
        nested = layout::Node::with_children(viewport().size(), vec![nested]);
    }
    cache.record(Layout::new(&nested), viewport(), true);
    assert_eq!(snapshot(&cache), vec![viewport()]);
}
