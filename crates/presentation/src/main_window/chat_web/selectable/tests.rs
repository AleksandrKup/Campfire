use super::*;

#[derive(Default)]
struct MemoryClipboard(Option<String>);
impl Clipboard for MemoryClipboard {
    fn read(&self, _: clipboard::Kind) -> Option<String> {
        self.0.clone()
    }
    fn write(&mut self, _: clipboard::Kind, value: String) {
        self.0 = Some(value);
    }
}

struct Harness<'a> {
    element: Element<'a, Action>,
    tree: Tree,
    node: layout::Node,
    renderer: iced::Renderer,
    clipboard: MemoryClipboard,
    viewport: Size,
}
impl<'a> Harness<'a> {
    fn new(element: Element<'a, Action>) -> Self {
        Self::with_size(element, Size::new(220.0, 1000.0))
    }
    fn with_size(mut element: Element<'a, Action>, viewport: Size) -> Self {
        let renderer =
            iced::Renderer::Secondary(iced_tiny_skia::Renderer::new(Font::DEFAULT, 16.into()));
        let mut tree = Tree::new(element.as_widget());
        let node = element.as_widget_mut().layout(
            &mut tree,
            &renderer,
            &layout::Limits::new(Size::ZERO, viewport),
        );
        Self {
            element,
            tree,
            node,
            renderer,
            clipboard: MemoryClipboard::default(),
            viewport,
        }
    }
    fn dispatch(&mut self, event: Event, pointer: Point) -> Vec<Action> {
        self.dispatch_captured(event, pointer, false)
    }
    fn dispatch_captured(&mut self, event: Event, pointer: Point, captured: bool) -> Vec<Action> {
        let mut messages = Vec::new();
        let mut shell = Shell::new(&mut messages);
        if captured {
            shell.capture_event();
        }
        self.element.as_widget_mut().update(
            &mut self.tree,
            &event,
            Layout::new(&self.node),
            mouse::Cursor::Available(pointer),
            &self.renderer,
            &mut self.clipboard,
            &mut shell,
            &Rectangle::with_size(self.viewport),
        );
        messages
    }
    fn press(&mut self, point: Point) {
        self.dispatch(
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
            point,
        );
    }
    fn drag(&mut self, point: Point) {
        self.dispatch(
            Event::Mouse(mouse::Event::CursorMoved { position: point }),
            point,
        );
    }
    fn release(&mut self, point: Point) -> Vec<Action> {
        self.dispatch(
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
            point,
        )
    }
    fn copy(&mut self) {
        self.copy_key("c");
    }
    fn copy_key(&mut self, key: &str) {
        self.dispatch(
            Event::Keyboard(keyboard::Event::KeyPressed {
                key: keyboard::Key::Character(key.into()),
                modified_key: keyboard::Key::Character(key.into()),
                physical_key: keyboard::key::Physical::Code(keyboard::key::Code::KeyC),
                location: keyboard::Location::Standard,
                modifiers: keyboard::Modifiers::CTRL,
                text: None,
                repeat: false,
            }),
            Point::ORIGIN,
        );
    }
}

fn bottom_history<'a>(rows: impl IntoIterator<Item = Element<'a, Action>>) -> Element<'a, Action> {
    use iced::widget::{Column, container, scrollable, space};
    let rows = rows
        .into_iter()
        .fold(Column::new().push(space().height(1000)), |column, row| {
            column.push(container(row).height(60))
        });
    container(scrollable(rows).width(220).height(120).anchor_bottom())
        .padding(iced::Padding::ZERO.top(30).left(20))
        .into()
}

#[test]
fn selection_uses_scrolled_content_coordinates_before_and_after_wheel_scrolling() {
    for reverse in [false, true] {
        let rows = (0..6).map(|index| {
            plain(
                format!("Первая\nСтрока {index}").into(),
                15.0,
                1.42,
                Font::DEFAULT,
            )
        });
        let mut view = Harness::with_size(bottom_history(rows), Size::new(260.0, 180.0));
        // The last row is visible at y=90 despite being over 1,300 px into
        // the scroll content. Both endpoints are on its second text line.
        let left = Point::new(21.0, 122.0);
        let right = Point::new(225.0, 122.0);
        for expected in ["Строка 5", "Строка 4"] {
            let (start, end) = if reverse {
                (right, left)
            } else {
                (left, right)
            };
            view.press(start);
            view.drag(end);
            assert!(view.release(end).is_empty());
            view.copy();
            assert_eq!(view.clipboard.0.as_deref(), Some(expected));
            // The next drag uses the same window positions after scrolling,
            // without a CursorMoved event to refresh any cached coordinates.
            view.dispatch(
                Event::Mouse(mouse::Event::WheelScrolled {
                    delta: mouse::ScrollDelta::Pixels { x: 0.0, y: 60.0 },
                }),
                left,
            );
        }
    }
}

#[test]
fn scrolled_link_selection_continues_outside_the_viewport_without_opening_the_link() {
    let url = WebLink::parse("https://example.com/").unwrap();
    let spans: Vec<_> = (0..6)
        .map(|index| {
            vec![
                iced::widget::span("Первая\n"),
                iced::widget::span(format!("Ссылка {index}")).link(url.clone()),
            ]
        })
        .collect();
    let rows = spans.iter().map(|spans| rich(spans));
    let mut view = Harness::with_size(bottom_history(rows), Size::new(260.0, 180.0));
    view.press(Point::new(21.0, 122.0));
    // Scrollable levitates the translated cursor outside its viewport. An
    // already active drag still needs its position to select the final line.
    let outside = Point::new(225.0, 170.0);
    view.drag(outside);
    assert!(view.release(outside).is_empty());
    view.copy();
    assert_eq!(view.clipboard.0.as_deref(), Some("Ссылка 5"));
}

#[test]
fn selection_copy_works_in_russian_layout_and_with_caps_lock() {
    let mut view = Harness::new(plain("Текст".into(), 15.0, 1.42, Font::DEFAULT));
    view.press(Point::new(0.0, 1.0));
    view.drag(Point::new(219.0, 100.0));
    view.release(Point::new(219.0, 100.0));
    for key in ["с", "C", "С"] {
        view.clipboard.0 = None;
        view.copy_key(key);
        assert_eq!(view.clipboard.0.as_deref(), Some("Текст"));
    }
}

#[test]
fn overlay_captured_click_cannot_follow_a_link_underneath() {
    let spans =
        [iced::widget::span("Ссылка").link(WebLink::parse("https://example.com/").unwrap())];
    let mut view = Harness::new(rich(&spans));
    let point = Point::new(4.0, 5.0);
    for captured_press in [false, true] {
        let pressed = view.dispatch_captured(
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
            point,
            captured_press,
        );
        let released = view.dispatch_captured(
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
            point,
            true,
        );
        assert!(pressed.is_empty());
        assert!(released.is_empty());
    }
}

#[test]
fn selection_copies_wrapped_unicode_and_explicit_newlines_in_both_directions() {
    let body = "Привет 👩‍💻! Строка достаточно длинная и переносится.\r\nВторая строка и ещё текст.";
    for reverse in [false, true] {
        let mut view = Harness::new(plain(body.into(), 15.0, 1.42, Font::DEFAULT));
        let first = Point::new(0.0, 1.0);
        let last = Point::new(219.0, view.node.size().height - 1.0);
        let (start, end) = if reverse {
            (last, first)
        } else {
            (first, last)
        };
        view.press(start);
        view.drag(end);
        view.release(end);
        view.copy();
        assert_eq!(view.clipboard.0.as_deref(), Some(body));
    }
}

#[test]
fn selection_uses_absolute_offsets_on_second_line_and_preserves_plain_layout() {
    let body = "Первая\nВторая";
    let mut view = Harness::new(plain(body.into(), 15.0, 1.42, Font::DEFAULT));
    let old = Harness::new(
        label(body)
            .size(15)
            .line_height(1.42)
            .wrapping(text::Wrapping::WordOrGlyph)
            .width(Length::Fill)
            .into(),
    );
    assert_eq!(view.node.size(), old.node.size());
    let y = view.node.size().height - 2.0;
    view.press(Point::new(0.0, y));
    view.drag(Point::new(219.0, y));
    view.release(Point::new(219.0, y));
    view.copy();
    assert_eq!(view.clipboard.0.as_deref(), Some("Вторая"));
}

#[test]
fn link_click_opens_but_link_drag_only_selects_rendered_text() {
    let url = WebLink::parse("https://example.com/").unwrap();
    let spans = [
        iced::widget::span("Ссылка")
            .link(url.clone())
            .underline(true),
        iced::widget::span(" и обычный текст").font(Font::MONOSPACE),
    ];
    let mut view = Harness::new(rich(&spans));
    let point = Point::new(4.0, 5.0);
    view.press(point);
    let actions = view.release(point);
    assert!(matches!(actions.as_slice(), [Action::OpenLink(link)] if link == &url));
    view.press(Point::new(0.0, 5.0));
    view.drag(Point::new(219.0, view.node.size().height - 1.0));
    assert!(
        view.release(Point::new(219.0, view.node.size().height - 1.0))
            .is_empty()
    );
    view.copy();
    assert_eq!(view.clipboard.0.as_deref(), Some("Ссылка и обычный текст"));
}

#[test]
fn clicking_elsewhere_or_reusing_a_virtual_row_clears_previous_selection() {
    let mut view = Harness::new(plain("Старое сообщение".into(), 15.0, 1.42, Font::DEFAULT));
    view.press(Point::new(0.0, 1.0));
    view.drag(Point::new(219.0, 100.0));
    view.release(Point::new(219.0, 100.0));
    view.copy();
    assert_eq!(view.clipboard.0.as_deref(), Some("Старое сообщение"));
    let next = plain("Новое сообщение".into(), 15.0, 1.42, Font::DEFAULT);
    next.as_widget().diff(&mut view.tree);
    assert!(
        view.tree
            .state
            .downcast_ref::<Selection>()
            .selected()
            .is_none()
    );
    view.press(Point::new(0.0, 1.0));
    view.drag(Point::new(219.0, 100.0));
    view.release(Point::new(219.0, 100.0));
    view.press(Point::new(250.0, 200.0));
    assert!(
        view.tree
            .state
            .downcast_ref::<Selection>()
            .selected()
            .is_none()
    );
}

#[test]
fn keyboard_focus_transfer_leaves_copy_to_the_search_or_composer() {
    let mut view = Harness::new(plain("Текст".into(), 15.0, 1.42, Font::DEFAULT));
    view.press(Point::new(0.0, 1.0));
    view.drag(Point::new(219.0, 100.0));
    view.release(Point::new(219.0, 100.0));
    view.element.as_widget_mut().operate(
        &mut view.tree,
        Layout::new(&view.node),
        &view.renderer,
        &mut iced::advanced::widget::operation::focusable::focus::<()>(iced::widget::Id::new(
            "room-composer",
        )),
    );
    view.copy();
    assert!(view.clipboard.0.is_none());
}

#[test]
fn selection_survives_relayout_without_reshaping_unchanged_text() {
    let body = "Длинное сообщение с переносом по ширине окна";
    let mut view = Harness::new(plain(body.into(), 15.0, 1.42, Font::DEFAULT));
    view.press(Point::new(0.0, 1.0));
    view.drag(Point::new(219.0, 999.0));
    view.release(Point::new(219.0, 999.0));
    let shaped = view
        .tree
        .state
        .downcast_ref::<Selection>()
        .geometry
        .as_ref()
        .unwrap()
        .paragraph
        .clone();
    view.node = view.element.as_widget_mut().layout(
        &mut view.tree,
        &view.renderer,
        &layout::Limits::new(Size::ZERO, Size::new(220.0, 1000.0)),
    );
    let same = &view
        .tree
        .state
        .downcast_ref::<Selection>()
        .geometry
        .as_ref()
        .unwrap()
        .paragraph;
    assert!(std::ptr::eq(shaped.buffer(), same.buffer()));
    view.node = view.element.as_widget_mut().layout(
        &mut view.tree,
        &view.renderer,
        &layout::Limits::new(Size::ZERO, Size::new(140.0, 1000.0)),
    );
    view.copy();
    assert_eq!(view.clipboard.0.as_deref(), Some(body));
}
