// Use the software renderer so widget behavior is checked in release builds too.
use super::*;
use iced::{
    advanced::{Shell, clipboard},
    widget::{mouse_area, row, space, stack},
};

#[derive(Clone, Debug, PartialEq)]
enum Action {
    Dismiss,
    Open(u8, Point),
    UnderlyingScroll,
}

type TestElement = Element<'static, Action, Theme, iced_tiny_skia::Renderer>;

fn renderer() -> iced_tiny_skia::Renderer {
    iced_tiny_skia::Renderer::new(iced::Font::DEFAULT, 16.into())
}

fn panel(content: TestElement, behavior: Behavior<'static, Action>) -> TestElement {
    Element::new(Panel { content, behavior })
}

fn trigger_tile(id: u8, button: mouse::Button) -> TestElement {
    panel(
        space().width(160).height(120).into(),
        Behavior::Trigger(button, Box::new(move |point| Action::Open(id, point))),
    )
}

fn layout_element(element: &mut TestElement, tree: &mut Tree, size: Size) -> layout::Node {
    element
        .as_widget_mut()
        .layout(tree, &renderer(), &layout::Limits::new(Size::ZERO, size))
}

fn dispatch(
    element: &mut TestElement,
    tree: &mut Tree,
    node: &layout::Node,
    event: Event,
    cursor: mouse::Cursor,
) -> (Vec<Action>, bool) {
    let mut messages = Vec::new();
    let captured = {
        let mut shell = Shell::new(&mut messages);
        element.as_widget_mut().update(
            tree,
            &event,
            Layout::new(node),
            cursor,
            &renderer(),
            &mut clipboard::Null,
            &mut shell,
            &Rectangle::with_size(node.size()),
        );
        shell.is_event_captured()
    };
    (messages, captured)
}

fn menu_over_tiles(button: mouse::Button) -> TestElement {
    let base = mouse_area(row![trigger_tile(1, button), trigger_tile(2, button)].spacing(20))
        .on_scroll(|_| Action::UnderlyingScroll);
    let menu = panel(
        space().width(80).height(60).into(),
        Behavior::Dismiss(Box::new(|| Action::Dismiss)),
    );
    stack![
        base,
        panel(menu, Behavior::Position(Point::new(40.0, 40.0))),
    ]
    .width(Length::Fill)
    .height(Length::Fill)
    .into()
}

#[test]
fn menu_layout_stays_inside_every_window_corner_and_small_viewports() {
    let viewport = Size::new(800.0, 600.0);
    for anchor in [
        Point::ORIGIN,
        Point::new(800.0, 0.0),
        Point::new(0.0, 600.0),
        Point::new(800.0, 600.0),
        Point::new(350.0, 240.0),
    ] {
        let mut element = panel(
            space().width(180).height(100).into(),
            Behavior::Position(anchor),
        );
        let mut tree = Tree::new(element.as_widget());
        let node = layout_element(&mut element, &mut tree, viewport);
        assert_eq!(
            node.children().len(),
            1,
            "native mask expects one panel child"
        );
        let bounds = node.children()[0].bounds();
        assert!(bounds.x >= WINDOW_MARGIN && bounds.y >= WINDOW_MARGIN);
        assert!(bounds.x + bounds.width <= viewport.width - WINDOW_MARGIN);
        assert!(bounds.y + bounds.height <= viewport.height - WINDOW_MARGIN);
        if anchor == Point::new(350.0, 240.0) {
            assert_eq!(bounds.position(), anchor);
        }
    }

    for viewport in [Size::new(320.0, 200.0), Size::new(9.0, 7.0)] {
        let mut element = panel(
            space().width(2000).height(1000).into(),
            Behavior::Position(Point::new(900.0, 900.0)),
        );
        let mut tree = Tree::new(element.as_widget());
        let node = layout_element(&mut element, &mut tree, viewport);
        let bounds = node.children()[0].bounds();
        assert!(bounds.x >= 0.0 && bounds.y >= 0.0);
        assert!(bounds.x + bounds.width <= viewport.width);
        assert!(bounds.y + bounds.height <= viewport.height);
    }
}

#[test]
fn right_click_uses_the_exact_logical_window_position() {
    let mut element = panel(
        space().width(40).height(28).into(),
        Behavior::Trigger(
            mouse::Button::Right,
            Box::new(|anchor| Action::Open(1, anchor)),
        ),
    );
    let mut tree = Tree::new(element.as_widget());
    let node = layout_element(&mut element, &mut tree, Size::new(800.0, 600.0))
        .move_to(Point::new(200.0, 80.0));
    let point = Point::new(222.5, 85.75);
    let (messages, captured) = dispatch(
        &mut element,
        &mut tree,
        &node,
        Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right)),
        mouse::Cursor::Available(point),
    );
    assert!(captured);
    assert_eq!(messages, vec![Action::Open(1, point)]);
}

fn ellipsis_button() -> TestElement {
    let position = Rc::new(Cell::new(Point::ORIGIN));
    let activation = position.clone();
    let button: Element<'static, (), Theme, iced_tiny_skia::Renderer> =
        iced::widget::button(space().width(40).height(28))
            .padding(0)
            .on_press(())
            .into();
    panel(
        button.map(move |()| Action::Open(1, activation.get())),
        Behavior::ButtonAnchor(position),
    )
}

#[test]
fn real_ellipsis_button_retains_press_state_across_rebuild_and_anchors_below_itself() {
    let mut element = ellipsis_button();
    let mut tree = Tree::new(element.as_widget());
    let node = layout_element(&mut element, &mut tree, Size::new(800.0, 600.0))
        .move_to(Point::new(200.0, 80.0));
    let (messages, captured) = dispatch(
        &mut element,
        &mut tree,
        &node,
        Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
        mouse::Cursor::Available(Point::new(222.5, 85.75)),
    );
    assert!(captured);
    assert!(messages.is_empty(), "the real button activates on release");

    let mut rebuilt = ellipsis_button();
    tree.diff(rebuilt.as_widget());
    let node = layout_element(&mut rebuilt, &mut tree, Size::new(800.0, 600.0))
        .move_to(Point::new(400.0, 150.0));
    let (messages, captured) = dispatch(
        &mut rebuilt,
        &mut tree,
        &node,
        Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
        mouse::Cursor::Available(Point::new(412.0, 155.0)),
    );
    assert!(captured);
    assert_eq!(messages, vec![Action::Open(1, Point::new(400.0, 178.0))]);
}

#[test]
fn outside_right_click_switches_tiles_but_left_click_only_dismisses() {
    for button in [mouse::Button::Right, mouse::Button::Left] {
        let mut element = menu_over_tiles(button);
        let mut tree = Tree::new(element.as_widget());
        let node = layout_element(&mut element, &mut tree, Size::new(400.0, 300.0));
        let point = Point::new(250.0, 60.0);
        let (messages, captured) = dispatch(
            &mut element,
            &mut tree,
            &node,
            Event::Mouse(mouse::Event::ButtonPressed(button)),
            mouse::Cursor::Available(point),
        );
        assert!(captured);
        assert_eq!(
            messages,
            if button == mouse::Button::Right {
                vec![Action::Dismiss, Action::Open(2, point)]
            } else {
                vec![Action::Dismiss]
            }
        );
    }
}

#[test]
fn blank_menu_area_blocks_tile_clicks_and_scrolling_beneath_it() {
    for event in [
        Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
        Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right)),
        Event::Mouse(mouse::Event::WheelScrolled {
            delta: mouse::ScrollDelta::Lines { x: 0.0, y: -1.0 },
        }),
    ] {
        let button = if matches!(
            event,
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left))
        ) {
            mouse::Button::Left
        } else {
            mouse::Button::Right
        };
        let mut element = menu_over_tiles(button);
        let mut tree = Tree::new(element.as_widget());
        let node = layout_element(&mut element, &mut tree, Size::new(400.0, 300.0));
        let (messages, _) = dispatch(
            &mut element,
            &mut tree,
            &node,
            event,
            mouse::Cursor::Available(Point::new(70.0, 60.0)),
        );
        assert!(
            messages.is_empty(),
            "menu background must not activate a tile: {messages:?}"
        );
    }
}

#[test]
fn escape_dismisses_once_and_is_captured_before_the_global_fullscreen_shortcut() {
    let mut element = menu_over_tiles(mouse::Button::Right);
    let mut tree = Tree::new(element.as_widget());
    let node = layout_element(&mut element, &mut tree, Size::new(400.0, 300.0));
    let escape = keyboard::Key::Named(keyboard::key::Named::Escape);
    let (messages, captured) = dispatch(
        &mut element,
        &mut tree,
        &node,
        Event::Keyboard(keyboard::Event::KeyPressed {
            key: escape.clone(),
            modified_key: escape,
            physical_key: keyboard::key::Physical::Code(keyboard::key::Code::Escape),
            location: keyboard::Location::Standard,
            modifiers: keyboard::Modifiers::empty(),
            text: None,
            repeat: false,
        }),
        mouse::Cursor::Unavailable,
    );
    assert_eq!(messages, vec![Action::Dismiss]);
    assert!(captured);
}
