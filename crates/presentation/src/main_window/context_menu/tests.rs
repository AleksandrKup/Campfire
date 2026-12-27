// Use the software renderer so widget behavior is checked in release builds too.
use super::*;
use iced::{
    advanced::{Shell, clipboard},
    widget::{column, container, mouse_area, row, scrollable, space, stack},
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

fn window_pointer(content: TestElement) -> TestElement {
    panel(
        content,
        Behavior::WindowPointer(Box::new(|message, pointer| match message {
            Action::Open(target, _) => Action::Open(target, pointer),
            other => other,
        })),
    )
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

#[test]
fn exit_confirmation_preserves_editor_focus_but_blocks_input_underneath() {
    use iced::keyboard::{
        Key, Modifiers,
        key::{Code, Named, Physical},
    };
    use iced::widget::text_input;
    type Input =
        text_input::State<<iced_tiny_skia::Renderer as iced::advanced::text::Renderer>::Paragraph>;
    let editor = || -> TestElement {
        text_input("", "draft")
            .on_input(|_| Action::UnderlyingScroll)
            .on_submit(Action::Dismiss)
            .into()
    };
    let key = |key: Named, code: Code, modifiers: Modifiers| {
        Event::Keyboard(keyboard::Event::KeyPressed {
            key: Key::Named(key),
            modified_key: Key::Named(key),
            physical_key: Physical::Code(code),
            location: keyboard::Location::Standard,
            modifiers,
            text: None,
            repeat: false,
        })
    };
    let size = Size::new(360., 160.);
    let mut tree = Tree::new(window_pointer(editor()).as_widget());
    tree.children[0].state.downcast_mut::<Input>().focus();
    let mut blocked = panel(editor(), Behavior::BehindModal);
    tree.diff(blocked.as_widget());
    let node = layout_element(&mut blocked, &mut tree, size);
    for event in [
        key(Named::Enter, Code::Enter, Modifiers::empty()),
        key(Named::Enter, Code::Enter, Modifiers::CTRL),
        Event::InputMethod(iced::advanced::input_method::Event::Commit("abc".into())),
    ] {
        let (actions, captured) = dispatch(
            &mut blocked,
            &mut tree,
            &node,
            event,
            mouse::Cursor::Unavailable,
        );
        assert!(captured && actions.is_empty());
    }
    let escape = key(Named::Escape, Code::Escape, Modifiers::empty());
    let (actions, captured) = dispatch(
        &mut blocked,
        &mut tree,
        &node,
        escape,
        mouse::Cursor::Unavailable,
    );
    assert!(!captured && actions.is_empty());
    let mut resumed = window_pointer(editor());
    tree.diff(resumed.as_widget());
    let node = layout_element(&mut resumed, &mut tree, size);
    assert!(tree.children[0].state.downcast_ref::<Input>().is_focused());
    let enter = key(Named::Enter, Code::Enter, Modifiers::empty());
    let (actions, _) = dispatch(
        &mut resumed,
        &mut tree,
        &node,
        enter,
        mouse::Cursor::Unavailable,
    );
    assert_eq!(actions, [Action::Dismiss]);
}

fn menu_over_tiles(button: mouse::Button) -> TestElement {
    let base = mouse_area(row![trigger_tile(1, button), trigger_tile(2, button)].spacing(20))
        .on_scroll(|_| Action::UnderlyingScroll);
    let menu = panel(
        space().width(80).height(60).into(),
        Behavior::Dismiss(Box::new(|| Action::Dismiss)),
    );
    window_pointer(
        stack![
            base,
            panel(menu, Behavior::Position(Point::new(40.0, 40.0))),
        ]
        .width(Length::Fill)
        .height(Length::Fill)
        .into(),
    )
}

fn offset_scroll_area(content: TestElement, height: u32) -> TestElement {
    window_pointer(
        container(
            scrollable(content)
                .anchor_bottom()
                .width(300)
                .height(height),
        )
        .padding(iced::Padding {
            top: 80.0,
            left: 220.0,
            ..iced::Padding::ZERO
        })
        .width(Length::Fill)
        .height(Length::Fill)
        .into(),
    )
}

#[test]
fn scrolling_history_opens_each_message_at_the_window_cursor_instead_of_the_bottom_edge() {
    // At the bottom of 1440 px of history, Scrollable adds 1080 px to the
    // cursor seen by each child. Those content coordinates must not escape.
    let rows = column((0..12).map(|id| trigger_tile(id, mouse::Button::Right)));
    let mut element = offset_scroll_area(rows.into(), 360);
    let mut tree = Tree::new(element.as_widget());
    let viewport = Size::new(800.0, 600.0);
    let node = layout_element(&mut element, &mut tree, viewport);
    for (target, point) in [
        (9, Point::new(250.0, 100.0)),
        (10, Point::new(250.0, 260.0)),
        (11, Point::new(250.0, 420.0)),
    ] {
        let (messages, captured) = dispatch(
            &mut element,
            &mut tree,
            &node,
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right)),
            mouse::Cursor::Available(point),
        );
        assert!(captured);
        assert_eq!(messages, vec![Action::Open(target, point)]);
        let Action::Open(_, anchor) = messages[0] else {
            unreachable!()
        };
        let mut menu = panel(
            space().width(180).height(280).into(),
            Behavior::Position(anchor),
        );
        let mut menu_tree = Tree::new(menu.as_widget());
        let menu_node = layout_element(&mut menu, &mut menu_tree, viewport);
        assert_eq!(
            menu_node.children()[0].bounds().position(),
            Point::new(point.x, point.y.min(312.0)),
            "only a menu that would exceed the window should move upward"
        );
    }

    // No CursorMoved or rebuilt layout between the wheel and right click:
    // a cached translation/global-pointer subscription would be stale here.
    let pointer = Point::new(250.0, 260.0);
    let (_, captured) = dispatch(
        &mut element,
        &mut tree,
        &node,
        Event::Mouse(mouse::Event::WheelScrolled {
            delta: mouse::ScrollDelta::Pixels { x: 0.0, y: 240.0 },
        }),
        mouse::Cursor::Available(pointer),
    );
    assert!(captured);
    let (messages, captured) = dispatch(
        &mut element,
        &mut tree,
        &node,
        Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right)),
        mouse::Cursor::Available(pointer),
    );
    assert!(captured);
    assert_eq!(messages, vec![Action::Open(8, pointer)]);
}

#[test]
fn nested_horizontal_and_vertical_scroll_keep_window_coordinates_for_context_menus() {
    let horizontal = scrollable(row((0..12).map(|id| trigger_tile(id, mouse::Button::Right))))
        .horizontal()
        .anchor_right()
        .width(300)
        .height(120);
    let mut element = offset_scroll_area(column![space().height(720), horizontal].into(), 240);
    let mut tree = Tree::new(element.as_widget());
    let node = layout_element(&mut element, &mut tree, Size::new(800.0, 600.0));
    for (target, pointer) in [
        (10, Point::new(250.0, 220.0)),
        (11, Point::new(450.0, 220.0)),
    ] {
        let (messages, captured) = dispatch(
            &mut element,
            &mut tree,
            &node,
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right)),
            mouse::Cursor::Available(pointer),
        );
        assert!(captured);
        assert_eq!(messages, vec![Action::Open(target, pointer)]);
    }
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
    window_pointer(panel(
        button.map(move |()| Action::Open(1, activation.get())),
        Behavior::ButtonAnchor(position),
    ))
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
