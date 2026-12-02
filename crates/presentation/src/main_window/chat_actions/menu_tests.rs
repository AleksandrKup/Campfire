use super::*;
use campfire_application::profile::Language;
use iced::{
    Event, Font, Rectangle, Size,
    advanced::{Layout, Shell, clipboard, layout, renderer, widget::Tree},
    mouse,
};

fn message() -> RoomMessage {
    RoomMessage {
        author_id: "local".into(),
        id: "message".into(),
        author: "Автор сообщения".into(),
        text: "Сообщение для проверки меню".into(),
        media: None,
        media_payload: None,
        timestamp: 100,
        edited: false,
        channel: Default::default(),
        own: true,
        deleted: false,
        editable: true,
        reply_to: None,
        reactions: Vec::new(),
        attachments: Vec::new(),
    }
}

fn state(message: &RoomMessage, pinned: bool) -> State {
    let target = MessageTarget::from(message);
    let mut state = State::new(true);
    state.context_loaded = true;
    state.menu = Some(target.clone());
    if pinned {
        state.personal_pins.insert(target.clone());
        state.shared_pins_changed(vec![target]);
    }
    state
}

fn software_renderer() -> iced::Renderer {
    appearance::configure_system_fonts();
    iced::Renderer::Secondary(iced_tiny_skia::Renderer::new(Font::DEFAULT, 16.into()))
}

fn near(left: f32, right: f32) -> bool {
    (left - right).abs() < 0.1
}

fn contained(outer: Rectangle, inner: Rectangle) -> bool {
    inner.x >= outer.x - 0.1
        && inner.y >= outer.y - 0.1
        && inner.x + inner.width <= outer.x + outer.width + 0.1
        && inner.y + inner.height <= outer.y + outer.height + 0.1
}

fn check_descendants(layout: Layout<'_>, outer: Rectangle) {
    assert!(
        contained(outer, layout.bounds()),
        "control exceeds menu: {:?} outside {outer:?}",
        layout.bounds()
    );
    for child in layout.children() {
        check_descendants(child, outer);
    }
}

fn assert_menu_labels_are_rendered(pixels: &[u8], node: &layout::Node, theme: &iced::Theme) {
    let menu = Layout::new(node).children().next().unwrap();
    let scrollable = menu.children().next().unwrap();
    let content = scrollable.children().next().unwrap();
    let actions = content.children().nth(2).unwrap();
    let pixel_at = |x: usize, y: usize| &pixels[(y * 320 + x) * 4..][..4];
    let luminance = |pixel: &[u8]| {
        let linear = |channel: u8| {
            let value = f64::from(channel) / 255.0;
            if value <= 0.04045 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(pixel[0]) + 0.7152 * linear(pixel[1]) + 0.0722 * linear(pixel[2])
    };
    for (index, label) in [
        (0, "reply"),
        (1, "edit"),
        (3, "personal pin"),
        (4, "room pin"),
        (6, "delete"),
    ] {
        let action = actions.children().nth(index).unwrap();
        let bounds = action.children().next().unwrap().bounds();
        let expected = if index == 6 {
            appearance::danger(theme, button::Status::Active)
        } else {
            appearance::link(theme, button::Status::Active)
        }
        .text_color
        .into_rgba8();
        let background = luminance(pixel_at(
            (action.bounds().x + 3.0) as usize,
            action.bounds().center_y() as usize,
        ));
        let mut strong_pixels = 0;
        let mut maximum_contrast = 0.0_f64;
        for y in bounds.y.floor() as usize..(bounds.y + bounds.height).ceil() as usize {
            for x in bounds.x.floor() as usize..(bounds.x + bounds.width).ceil() as usize {
                let pixel = pixel_at(x, y);
                // Antialiased edges may vary with the installed font. Interior glyph
                // pixels must still use the Active foreground, never Disabled gray.
                if (0..3).all(|channel| pixel[channel].abs_diff(expected[channel]) <= 12) {
                    strong_pixels += 1;
                    let foreground = luminance(pixel);
                    maximum_contrast = maximum_contrast.max(
                        (foreground.max(background) + 0.05) / (foreground.min(background) + 0.05),
                    );
                }
            }
        }
        assert!(
            strong_pixels >= 5,
            "{label}: only {strong_pixels} glyph pixels use Active {expected:?}; text may be missing or Disabled"
        );
        assert!(
            maximum_contrast >= 4.5,
            "{label}: insufficient text contrast {maximum_contrast:.2}"
        );
    }
}

#[test]
fn real_message_menu_fits_each_corner_at_75_to_200_percent_with_both_pin_states() {
    let message = message();
    let reactions = super::super::reactions::Controls::default();
    let renderer = software_renderer();
    for language in [Language::Russian, Language::English] {
        let copy = crate::localization::main_window_copy(language);
        for pinned in [false, true] {
            let state = state(&message, pinned);
            for scale in [0.75, 1.0, 1.25, 1.5, 1.75, 2.0] {
                let viewport = Size::new(1280.0 / scale, 720.0 / scale);
                for anchor in [
                    Point::ORIGIN,
                    Point::new(viewport.width, 0.0),
                    Point::new(0.0, viewport.height),
                    Point::new(viewport.width, viewport.height),
                ] {
                    let menu = context_menu(
                        Some(&message),
                        &state,
                        &reactions,
                        copy.chat_actions,
                        copy.reactions,
                        true,
                    );
                    let mut element = super::super::context_menu::positioned(menu, anchor);
                    let mut tree = Tree::new(element.as_widget());
                    let node = element.as_widget_mut().layout(
                        &mut tree,
                        &renderer,
                        &layout::Limits::new(Size::ZERO, viewport),
                    );
                    let menu = Layout::new(&node).children().next().unwrap();
                    let bounds = menu.bounds();
                    assert!(near(bounds.width, 264.0));
                    assert!(contained(
                        Rectangle::new(
                            Point::new(8.0, 8.0),
                            Size::new(viewport.width - 16.0, viewport.height - 16.0)
                        ),
                        bounds
                    ));
                    check_descendants(menu, bounds);
                }
            }
        }
    }
}

#[test]
fn real_message_menu_long_labels_wrap_and_small_window_scrolls_to_delete() {
    let message = message();
    let state = state(&message, true);
    let reactions = super::super::reactions::Controls::default();
    let copy = crate::localization::main_window_copy(Language::Russian);
    let mut chat_copy = copy.chat_actions;
    chat_copy.unpin_for_room = "Открепить это сообщение для всех участников текущей комнаты";
    let renderer = software_renderer();
    let menu = context_menu(
        Some(&message),
        &state,
        &reactions,
        chat_copy,
        copy.reactions,
        true,
    );
    let mut element = super::super::context_menu::positioned(menu, Point::new(300.0, 190.0));
    let mut tree = Tree::new(element.as_widget());
    let viewport = Rectangle::with_size(Size::new(320.0, 200.0));
    let node = element.as_widget_mut().layout(
        &mut tree,
        &renderer,
        &layout::Limits::new(Size::ZERO, viewport.size()),
    );
    let menu = Layout::new(&node).children().next().unwrap();
    assert!(contained(viewport, menu.bounds()));
    let cursor = mouse::Cursor::Available(menu.bounds().center());
    let mut messages = Vec::new();
    element.as_widget_mut().update(
        &mut tree,
        &Event::Mouse(mouse::Event::WheelScrolled {
            delta: mouse::ScrollDelta::Lines { x: 0.0, y: -100.0 },
        }),
        Layout::new(&node),
        cursor,
        &renderer,
        &mut clipboard::Null,
        &mut Shell::new(&mut messages),
        &viewport,
    );
    // At the bottom of the real scrollable, the final action is the delete row.
    let point = Point::new(
        menu.bounds().center_x(),
        menu.bounds().y + menu.bounds().height - 20.0,
    );
    for button in [
        mouse::Event::ButtonPressed(mouse::Button::Left),
        mouse::Event::ButtonReleased(mouse::Button::Left),
    ] {
        element.as_widget_mut().update(
            &mut tree,
            &Event::Mouse(button),
            Layout::new(&node),
            mouse::Cursor::Available(point),
            &renderer,
            &mut clipboard::Null,
            &mut Shell::new(&mut messages),
            &viewport,
        );
    }
    assert!(messages.iter().any(|message| matches!(
        message,
        super::super::Message::ChatActions(Message::Delete(_))
    )));
}

#[test]
fn real_message_menu_reply_edit_and_both_pin_buttons_dispatch_the_correct_action() {
    let message = message();
    let reactions = super::super::reactions::Controls::default();
    let renderer = software_renderer();
    for language in [Language::Russian, Language::English] {
        let copy = crate::localization::main_window_copy(language);
        for pinned in [false, true] {
            let state = state(&message, pinned);
            for action_index in [0, 1, 3, 4] {
                let menu = context_menu(
                    Some(&message),
                    &state,
                    &reactions,
                    copy.chat_actions,
                    copy.reactions,
                    true,
                );
                let mut element =
                    super::super::context_menu::positioned(menu, Point::new(20.0, 20.0));
                let mut tree = Tree::new(element.as_widget());
                let viewport = Rectangle::with_size(Size::new(640.0, 480.0));
                let node = element.as_widget_mut().layout(
                    &mut tree,
                    &renderer,
                    &layout::Limits::new(Size::ZERO, viewport.size()),
                );
                let menu = Layout::new(&node).children().next().unwrap();
                let scrollable = menu.children().next().unwrap();
                let content = scrollable.children().next().unwrap();
                let actions = content.children().nth(2).unwrap();
                let action = actions.children().nth(action_index).unwrap().bounds();
                assert!(contained(menu.bounds(), action));
                let cursor = mouse::Cursor::Available(action.center());
                let mut messages = Vec::new();
                for event in [
                    Event::Window(iced::window::Event::RedrawRequested(Instant::now())),
                    Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
                    Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
                ] {
                    element.as_widget_mut().update(
                        &mut tree,
                        &event,
                        Layout::new(&node),
                        cursor,
                        &renderer,
                        &mut clipboard::Null,
                        &mut Shell::new(&mut messages),
                        &viewport,
                    );
                }
                let [super::super::Message::ChatActions(action)] = messages.as_slice() else {
                    panic!("menu action {action_index} did not emit exactly one command");
                };
                match (action_index, action) {
                    (0, Message::Reply { target, author }) => {
                        assert!(target.matches(&message));
                        assert_eq!(author, &message.author);
                    }
                    (1, Message::Edit { target, text }) => {
                        assert!(target.matches(&message));
                        assert_eq!(text, &message.text);
                    }
                    (
                        3,
                        Message::Pin {
                            scope: PinScope::Personal,
                            target,
                            pinned: value,
                        },
                    )
                    | (
                        4,
                        Message::Pin {
                            scope: PinScope::Shared,
                            target,
                            pinned: value,
                        },
                    ) => {
                        assert!(target.matches(&message));
                        assert_eq!(*value, !pinned);
                    }
                    _ => panic!("wrong command from menu action {action_index}"),
                }
            }
        }
    }
}

#[test]
fn real_message_menu_headless_render_has_content_and_can_export_one_preview() {
    use renderer::Headless;
    let message = message();
    let state = state(&message, true);
    let reactions = super::super::reactions::Controls::default();
    let copy = crate::localization::main_window_copy(Language::Russian);
    let mut renderer = software_renderer();
    let size = Size::new(320.0, 340.0);
    let menu = context_menu(
        Some(&message),
        &state,
        &reactions,
        copy.chat_actions,
        copy.reactions,
        true,
    );
    let mut element = super::super::context_menu::positioned(menu, Point::new(20.0, 20.0));
    let mut tree = Tree::new(element.as_widget());
    let node = element.as_widget_mut().layout(
        &mut tree,
        &renderer,
        &layout::Limits::new(Size::ZERO, size),
    );
    let theme = appearance::theme(Default::default());
    // Iced resolves each button's current status during RedrawRequested. Drawing a
    // new widget before this event would use its default Disabled appearance.
    element.as_widget_mut().update(
        &mut tree,
        &Event::Window(iced::window::Event::RedrawRequested(Instant::now())),
        Layout::new(&node),
        mouse::Cursor::Unavailable,
        &renderer,
        &mut clipboard::Null,
        &mut Shell::new(&mut Vec::new()),
        &Rectangle::with_size(size),
    );
    element.as_widget().draw(
        &tree,
        &mut renderer,
        &theme,
        &renderer::Style {
            text_color: appearance::TEXT,
        },
        Layout::new(&node),
        mouse::Cursor::Unavailable,
        &Rectangle::with_size(size),
    );
    let iced::Renderer::Secondary(renderer) = &mut renderer else {
        unreachable!()
    };
    let pixels = renderer.screenshot(Size::new(320, 340), 1.0, theme.palette().background);
    if let Some(path) = std::env::var_os("CAMPFIRE_MESSAGE_MENU_CAPTURE") {
        std::fs::write(path, &pixels).unwrap();
    }
    assert_eq!(pixels.len(), 320 * 340 * 4);
    assert_menu_labels_are_rendered(&pixels, &node, &theme);
}
