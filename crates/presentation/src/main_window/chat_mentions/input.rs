//! Room editor bindings keep sending distinct from inserting a line break.

use super::super::{Message, room_files};
use super::{COMPOSER_ID, appearance};
use iced::{
    Element, Length,
    keyboard::{Key, key::Named},
    widget::{Id, text_editor, text_input},
};

pub(super) fn view<'a>(
    content: &'a text_editor::Content,
    placeholder: String,
    editable: bool,
    can_send: bool,
) -> Element<'a, Message> {
    let mut editor = text_editor(content)
        .id(Id::new(COMPOSER_ID))
        .placeholder(placeholder)
        .padding([10, 2])
        .size(15)
        .height(Length::Shrink)
        .max_height(140)
        .style(|theme, status| {
            let status = match status {
                text_editor::Status::Active => text_input::Status::Active,
                text_editor::Status::Hovered => text_input::Status::Hovered,
                text_editor::Status::Focused { is_hovered } => {
                    text_input::Status::Focused { is_hovered }
                }
                text_editor::Status::Disabled => text_input::Status::Disabled,
            };
            let style = appearance::composer_input(theme, status);
            text_editor::Style {
                background: style.background,
                border: style.border,
                placeholder: style.placeholder,
                value: style.value,
                selection: style.selection,
            }
        })
        .key_binding(move |press| binding(press, can_send));
    if editable {
        editor = editor.on_action(Message::DraftAction);
    }
    editor.into()
}

fn binding(press: text_editor::KeyPress, can_send: bool) -> Option<text_editor::Binding<Message>> {
    use text_editor::{Binding, Status};
    if !matches!(press.status, Status::Focused { .. }) {
        return None;
    }
    if press.key == Key::Named(Named::Enter) && !press.modifiers.shift() {
        // Consume Enter even for an empty/oversized message. Only Shift+Enter edits it.
        return Some(if can_send {
            Binding::Custom(Message::Send)
        } else {
            Binding::Sequence(Vec::new())
        });
    }
    if press
        .key
        .to_latin(press.physical_key)
        .is_some_and(|key| key.eq_ignore_ascii_case(&'v'))
        && press.modifiers.command()
        && !press.modifiers.alt()
    {
        return Some(Binding::Sequence(vec![
            Binding::Paste,
            Binding::Custom(Message::Files(room_files::Message::PasteImage)),
        ]));
    }
    Binding::from_key_press(press)
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced::{
        Event, Font, Rectangle, Size,
        advanced::{
            Layout, Shell,
            clipboard::{self, Clipboard},
            layout, mouse,
            widget::{Tree, operation::focusable},
        },
        keyboard::{
            Modifiers,
            key::{Code, Physical},
        },
    };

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
        element: Element<'a, Message>,
        tree: Tree,
        node: layout::Node,
        renderer: iced::Renderer,
        clipboard: MemoryClipboard,
    }

    impl<'a> Harness<'a> {
        fn new(mut element: Element<'a, Message>) -> Self {
            let renderer =
                iced::Renderer::Secondary(iced_tiny_skia::Renderer::new(Font::DEFAULT, 16.into()));
            let mut tree = Tree::new(element.as_widget());
            let node = element.as_widget_mut().layout(
                &mut tree,
                &renderer,
                &layout::Limits::new(Size::ZERO, Size::new(450.0, 1000.0)),
            );
            Self {
                element,
                tree,
                node,
                renderer,
                clipboard: MemoryClipboard::default(),
            }
        }

        fn rebuild(&mut self, mut element: Element<'a, Message>) {
            self.tree.diff(element.as_widget());
            self.node = element.as_widget_mut().layout(
                &mut self.tree,
                &self.renderer,
                &layout::Limits::new(Size::ZERO, Size::new(450.0, 1000.0)),
            );
            self.element = element;
        }

        fn focus(&mut self, id: &'static str) {
            self.element.as_widget_mut().operate(
                &mut self.tree,
                Layout::new(&self.node),
                &self.renderer,
                &mut focusable::focus::<()>(Id::new(id)),
            );
        }

        fn dispatch(&mut self, press: text_editor::KeyPress) -> (Vec<Message>, bool) {
            let mut messages = Vec::new();
            let mut shell = Shell::new(&mut messages);
            self.element.as_widget_mut().update(
                &mut self.tree,
                &Event::Keyboard(iced::keyboard::Event::KeyPressed {
                    key: press.key,
                    modified_key: press.modified_key,
                    physical_key: press.physical_key,
                    modifiers: press.modifiers,
                    text: press.text,
                    location: iced::keyboard::Location::Standard,
                    repeat: false,
                }),
                Layout::new(&self.node),
                mouse::Cursor::Unavailable,
                &self.renderer,
                &mut self.clipboard,
                &mut shell,
                &Rectangle::with_size(Size::new(450.0, 1000.0)),
            );
            let captured = shell.is_event_captured();
            (messages, captured)
        }
    }

    fn press(key: Key, physical_key: Code, modifiers: Modifiers) -> text_editor::KeyPress {
        text_editor::KeyPress {
            modified_key: key.clone(),
            key,
            physical_key: Physical::Code(physical_key),
            modifiers,
            text: None,
            status: text_editor::Status::Focused { is_hovered: true },
        }
    }

    #[test]
    fn enter_sends_and_shift_enter_inserts_a_newline() {
        let enter = || press(Key::Named(Named::Enter), Code::Enter, Modifiers::empty());
        assert!(matches!(
            binding(enter(), true),
            Some(text_editor::Binding::Custom(Message::Send))
        ));
        assert!(
            matches!(binding(enter(), false), Some(text_editor::Binding::Sequence(actions)) if actions.is_empty())
        );
        for can_send in [false, true] {
            assert!(matches!(
                binding(
                    press(Key::Named(Named::Enter), Code::Enter, Modifiers::SHIFT),
                    can_send
                ),
                Some(text_editor::Binding::Enter)
            ));
        }
        let mut unfocused = enter();
        unfocused.status = text_editor::Status::Active;
        assert!(binding(unfocused, true).is_none());
    }

    #[test]
    fn clipboard_image_hook_keeps_native_text_paste_and_latin_key_mapping() {
        for key in ["v", "V", "м", "М"] {
            let binding = binding(
                press(Key::Character(key.into()), Code::KeyV, Modifiers::CTRL),
                true,
            );
            assert!(
                matches!(binding, Some(text_editor::Binding::Sequence(actions))
                if matches!(actions.as_slice(), [text_editor::Binding::Paste, text_editor::Binding::Custom(Message::Files(room_files::Message::PasteImage))]))
            );
        }
    }

    #[test]
    fn editor_keeps_single_line_geometry_and_bounds_multiline_growth() {
        for value in ["", "Текст 👩‍💻"] {
            let content = text_editor::Content::with_text(value);
            let editor = Harness::new(view(&content, "Сообщение".into(), true, true));
            let old = Harness::new(
                text_input("Сообщение", value)
                    .padding([10, 2])
                    .size(15)
                    .width(Length::Fill)
                    .style(appearance::composer_input)
                    .on_input(|_| Message::Send)
                    .into(),
            );
            assert_eq!(
                editor.node.size(),
                old.node.size(),
                "single-line geometry: {value}"
            );
        }
        let content = text_editor::Content::with_text(&"Строка\n".repeat(30));
        let editor = Harness::new(view(&content, String::new(), true, true));
        assert!(editor.node.size().height > 40.0 && editor.node.size().height <= 160.0);
    }

    #[test]
    fn focused_composer_keeps_typing_when_unread_banner_and_errors_change() {
        use crate::main_window::chat::chat_stack;
        use iced::widget::{column, text};

        let content = text_editor::Content::new();
        let chat = |unread: bool, error: bool| {
            chat_stack(
                if unread {
                    column![text("Room"), text("Unread")]
                } else {
                    column![text("Room")]
                },
                text("History").into(),
                if error {
                    column![text("Unavailable")]
                } else {
                    column![]
                },
                view(&content, String::new(), true, false),
            )
            .into()
        };
        let mut editor = Harness::new(chat(true, false));
        editor.focus(COMPOSER_ID);
        for (unread, error) in [(false, false), (false, true), (true, false)] {
            editor.rebuild(chat(unread, error));
            let mut key = press(Key::Character("x".into()), Code::KeyX, Modifiers::empty());
            key.text = Some("x".into());
            let (messages, captured) = editor.dispatch(key);
            assert!(
                captured
                    && matches!(
                        messages.as_slice(),
                        [Message::DraftAction(text_editor::Action::Edit(
                            text_editor::Edit::Insert('x')
                        ))]
                    )
            );
        }
    }

    #[test]
    fn editor_focus_operations_and_native_events_preserve_composer_shortcuts() {
        let mut content = text_editor::Content::with_text("Первая строка");
        content.perform(text_editor::Action::Move(text_editor::Motion::DocumentEnd));
        let edit = {
            let mut editor = Harness::new(view(&content, String::new(), true, true));
            let enter = || press(Key::Named(Named::Enter), Code::Enter, Modifiers::empty());
            assert!(editor.dispatch(enter()).0.is_empty());
            editor.focus(COMPOSER_ID);
            let (messages, captured) = editor.dispatch(enter());
            assert!(captured && matches!(messages.as_slice(), [Message::Send]));
            let (messages, captured) = editor.dispatch(press(
                Key::Named(Named::Enter),
                Code::Enter,
                Modifiers::SHIFT,
            ));
            assert!(captured);
            let [Message::DraftAction(action)] = messages.as_slice() else {
                panic!("expected newline action")
            };
            let edit = action.clone();
            assert_eq!(edit, text_editor::Action::Edit(text_editor::Edit::Enter));
            let (messages, captured) =
                editor.dispatch(press(Key::Named(Named::F6), Code::F6, Modifiers::empty()));
            assert!(
                messages.is_empty() && !captured,
                "F6 must reach panel navigation"
            );
            editor.focus(super::super::QUERY_ID);
            assert!(
                editor.dispatch(enter()).0.is_empty(),
                "the mention query owns Enter"
            );
            editor.focus(COMPOSER_ID);
            editor.clipboard.0 = Some("Текст\nиз буфера".into());
            let (messages, captured) = editor.dispatch(press(
                Key::Character("м".into()),
                Code::KeyV,
                Modifiers::CTRL,
            ));
            assert!(captured);
            assert!(
                matches!(messages.as_slice(), [Message::DraftAction(text_editor::Action::Edit(text_editor::Edit::Paste(text))), Message::Files(room_files::Message::PasteImage)] if text.as_str() == "Текст\nиз буфера")
            );
            edit
        };
        content.perform(edit);
        assert_eq!(content.text(), "Первая строка\n");
    }
}
