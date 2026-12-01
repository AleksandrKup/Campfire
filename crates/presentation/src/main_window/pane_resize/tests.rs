use super::*;
use iced::{Font, Pixels, advanced::clipboard};
use iced_tiny_skia::{
    Layer,
    graphics::{Viewport, damage},
};
use std::time::Instant;

#[test]
fn drag_publishes_once_per_frame_and_flushes_before_saving() {
    let mut divider = sidebar(Side::Channels);
    let mut tree = Tree::new(&divider);
    let size = Size::new(THICKNESS, 100.0);
    let node = layout::Node::new(size);
    let renderer = Renderer::new(Font::DEFAULT, Pixels(16.0));
    let mut messages = Vec::new();
    let mut dispatch = |event, x| {
        messages.clear();
        divider.as_widget_mut().update(
            &mut tree,
            &event,
            Layout::new(&node),
            mouse::Cursor::Available(Point::new(x, 40.0)),
            &renderer,
            &mut clipboard::Null,
            &mut Shell::new(&mut messages),
            &Rectangle::with_size(size),
        );
        messages.clone()
    };
    let moved = |x| {
        Event::Mouse(mouse::Event::CursorMoved {
            position: Point::new(x, 40.0),
        })
    };
    let redraw = Event::Window(window::Event::RedrawRequested(Instant::now()));
    assert!(
        dispatch(
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
            2.0
        )
        .is_empty()
    );
    assert!(dispatch(moved(3.4), 3.4).is_empty());
    assert!(dispatch(moved(7.8), 7.8).is_empty());
    assert!(matches!(
        dispatch(redraw.clone(), 7.8).as_slice(),
        [Message::ResizeSidebar(Side::Channels, 6.0)]
    ));
    assert!(dispatch(redraw, 7.8).is_empty());
    assert!(dispatch(moved(11.1), 11.1).is_empty());
    assert!(matches!(
        dispatch(
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
            11.1
        )
        .as_slice(),
        [
            Message::ResizeSidebar(Side::Channels, 3.0),
            Message::SaveSidebar
        ]
    ));
}

#[test]
fn moving_dividers_repaints_old_pixels_at_fractional_scales() {
    let size = Size::new(320, 200);
    let background = appearance::input(&Theme::Dark);
    let mut renderer = Renderer::new(Font::DEFAULT, Pixels(16.0));
    for scale in [1.25, 1.5] {
        let viewport = Viewport::with_physical_size(size, scale);
        let bounds = Rectangle::with_size(viewport.logical_size());
        let mut retained = tiny_skia::Pixmap::new(size.width, size.height).unwrap();
        let mut full = tiny_skia::Pixmap::new(size.width, size.height).unwrap();
        let mut mask = tiny_skia::Mask::new(size.width, size.height).unwrap();
        let mut previous = None;
        let sidebar = sidebar(Side::Channels);
        let call_stage = call_stage();
        let sidebar_tree = Tree::new(&sidebar);
        let stage_tree = Tree::new(&call_stage);
        let positions = [0.3, 10.7, 3.9, 30.1, 5.6, 16.4];
        for (frame, offset) in positions.into_iter().enumerate() {
            renderer.reset(bounds);
            let sidebar_node = layout::Node::new(Size::new(THICKNESS, bounds.height))
                .move_to(Point::new(26.0 + offset, 0.0));
            let stage_node = layout::Node::new(Size::new(bounds.width - 65.0, THICKNESS))
                .move_to(Point::new(64.3, 42.0 + offset));
            for (divider, tree, node) in [
                (&sidebar, &sidebar_tree, &sidebar_node),
                (&call_stage, &stage_tree, &stage_node),
            ] {
                let layout = Layout::new(node);
                let cursor = if frame % 2 == 0 {
                    mouse::Cursor::Available(layout.bounds().center())
                } else {
                    mouse::Cursor::Unavailable
                };
                divider.as_widget().draw(
                    tree,
                    &mut renderer,
                    &Theme::Dark,
                    &renderer::Style::default(),
                    layout,
                    cursor,
                    &bounds,
                );
            }

            let layers = renderer.layers().to_vec();
            let changed = previous.as_ref().map_or_else(
                || vec![bounds],
                |previous: &Vec<Layer>| {
                    damage::group(
                        damage::diff(previous, &layers, |layer| vec![layer.bounds], Layer::damage),
                        bounds,
                    )
                },
            );
            renderer.draw(
                &mut retained.as_mut(),
                &mut mask,
                &viewport,
                &changed,
                background,
            );
            renderer.draw(
                &mut full.as_mut(),
                &mut mask,
                &viewport,
                &[bounds],
                background,
            );
            assert!(
                retained.data() == full.data(),
                "stale pixels at scale {scale}, offset {offset}"
            );
            previous = Some(layers);
        }
    }
}
