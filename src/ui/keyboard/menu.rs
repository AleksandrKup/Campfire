use super::focus_outline;
use crate::{application_shortcuts::Shortcut, talk_shortcut::TalkShortcut};
use eframe::egui;

#[derive(Clone, Copy)]
enum KeyboardFocus {
    Entering,
    Inside,
}

pub(crate) fn over_children(
    interface: &mut egui::Ui,
    row: &egui::Response,
    id: egui::Id,
    label: &str,
    talk: Option<TalkShortcut>,
    contents: impl FnOnce(&mut egui::Ui),
) {
    let response = interface.interact(row.rect, id, egui::Sense::focusable_noninteractive());
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Other, response.enabled(), label)
    });
    if response.gained_focus() && !interface.clip_rect().contains_rect(response.rect) {
        response.scroll_to_me(Some(egui::Align::Center));
    }
    focus_outline(interface, &response, 5.0, super::accent_color());
    let right_clicked = interface.rect_contains_pointer(response.interact_rect)
        && interface.input(|input| input.pointer.secondary_clicked());
    context(&response, right_clicked, talk, contents);
}

pub(crate) fn on_widget(
    response: &egui::Response,
    talk: Option<TalkShortcut>,
    contents: impl FnOnce(&mut egui::Ui),
) {
    context(response, response.secondary_clicked(), talk, contents);
}

fn context(
    response: &egui::Response,
    right_clicked: bool,
    talk: Option<TalkShortcut>,
    contents: impl FnOnce(&mut egui::Ui),
) {
    let context = &response.ctx;
    let keyboard_open = !right_clicked
        && response.has_focus()
        && response.interact_rect.is_positive()
        && context.input_mut(|input| Shortcut::ContextMenu.take(input, talk));
    let state_id = egui::Popup::default_response_id(response).with("keyboard_focus");
    let keyboard_menu = !right_clicked
        && (keyboard_open
            || context
                .data(|data| data.get_temp::<KeyboardFocus>(state_id))
                .is_some());
    let open = if keyboard_open || right_clicked {
        Some(egui::SetOpenCommand::Bool(true))
    } else if response.clicked() {
        Some(egui::SetOpenCommand::Bool(false))
    } else {
        None
    };
    let mut popup = egui::Popup::context_menu(response).open_memory(open);
    if keyboard_menu {
        popup = popup.anchor(response);
    } else if right_clicked {
        context.data_mut(|data| data.remove::<KeyboardFocus>(state_id));
    }
    show(popup, response, keyboard_open, contents);
}

pub(crate) fn button(
    response: &egui::Response,
    popup: egui::Popup<'_>,
    contents: impl FnOnce(&mut egui::Ui),
) {
    let keyboard_open = response.clicked()
        && !response.clicked_by(egui::PointerButton::Primary)
        && !popup.is_open();
    if keyboard_open {
        response.ctx.input_mut(|input| {
            input.consume_key(egui::Modifiers::NONE, egui::Key::Enter);
            input.consume_key(egui::Modifiers::NONE, egui::Key::Space);
        });
    }
    show(popup, response, keyboard_open, contents);
}

fn show(
    popup: egui::Popup<'_>,
    trigger: &egui::Response,
    keyboard_open: bool,
    contents: impl FnOnce(&mut egui::Ui),
) {
    let context = &trigger.ctx;
    let popup_id = egui::Popup::default_response_id(trigger);
    let state_id = popup_id.with("keyboard_focus");
    let mut focus = context.data(|data| data.get_temp::<KeyboardFocus>(state_id));
    if keyboard_open {
        focus = Some(KeyboardFocus::Entering);
    }
    let escape = focus.is_some() && context.input(|input| input.key_pressed(egui::Key::Escape));
    let focused = focus.and_then(|_| {
        context
            .memory(|memory| memory.focused())
            .and_then(|id| context.read_response(id))
    });
    if matches!(focus, Some(KeyboardFocus::Inside))
        && focused
            .as_ref()
            .is_some_and(|response| response.layer_id.order < egui::Order::Foreground)
    {
        egui::Popup::close_id(context, popup_id);
    }
    popup.show(|interface| {
        if matches!(focus, Some(KeyboardFocus::Entering)) && !interface.is_sizing_pass() {
            interface.memory_mut(|memory| {
                if let Some(focused) = memory.focused() {
                    memory.surrender_focus(focused);
                }
                memory.move_focus(egui::FocusDirection::Next);
            });
            focus = Some(KeyboardFocus::Inside);
        }
        contents(interface);
    });
    if let Some(focus) = focus {
        if egui::Popup::is_id_open(context, popup_id) {
            context.data_mut(|data| data.insert_temp(state_id, focus));
        } else {
            context.data_mut(|data| data.remove::<KeyboardFocus>(state_id));
            if escape
                || focused
                    .is_some_and(|response| response.layer_id.order >= egui::Order::Foreground)
            {
                trigger.request_focus();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(key: egui::Key, modifiers: egui::Modifiers) -> Vec<egui::Event> {
        [true, false]
            .into_iter()
            .map(|pressed| egui::Event::Key {
                key,
                physical_key: Some(key),
                modifiers,
                pressed,
                repeat: false,
            })
            .collect()
    }

    #[test]
    fn keyboard_context_menu_focuses_first_action_and_restores_the_trigger() {
        let context = egui::Context::default();
        let trigger = egui::Id::new("message_actions");
        let mut actions = Vec::new();
        let mut draw = |events, set_focus| {
            let mut items = Vec::new();
            let mut output = context.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |interface| {
                    let row = egui::Frame::new().show(interface, |interface| {
                        interface.label("Сообщение");
                    });
                    if set_focus {
                        interface.memory_mut(|memory| memory.request_focus(trigger));
                    }
                    over_children(
                        interface,
                        &row.response,
                        trigger,
                        "Действия",
                        None,
                        |menu| {
                            for label in ["Ответить", "Закрепить"] {
                                let action = menu.button(label);
                                items.push(action.id);
                                if action.clicked() {
                                    actions.push(label);
                                    menu.close();
                                }
                            }
                        },
                    );
                    interface
                        .button("После сообщения")
                        .on_hover_text("Следующий элемент");
                },
            );
            output.textures_delta.clear();
            (context.memory(|memory| memory.focused()), items)
        };
        draw(vec![], true);
        draw(press(egui::Key::F10, egui::Modifiers::SHIFT), false);
        let (focused, items) = draw(vec![], false);
        assert_eq!(items.len(), 2);
        assert_eq!(focused, Some(items[0]));
        let (focused, _) = draw(press(egui::Key::Tab, egui::Modifiers::NONE), false);
        assert_eq!(focused, Some(items[1]));
        let (focused, _) = draw(press(egui::Key::Enter, egui::Modifiers::NONE), false);
        assert_eq!(focused, Some(trigger));

        draw(press(egui::Key::F10, egui::Modifiers::SHIFT), false);
        draw(vec![], false);
        let (focused, _) = draw(press(egui::Key::Escape, egui::Modifiers::NONE), false);
        assert_eq!(focused, Some(trigger));
        assert!(!egui::Popup::is_any_open(&context));
        assert_eq!(actions, ["Закрепить"]);
    }

    #[test]
    fn opening_a_toolbar_menu_does_not_also_activate_an_item() {
        let context = egui::Context::default();
        let mut count = 0;
        let mut draw = |events, set_focus| {
            let mut output = context.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |interface| {
                    let trigger = interface.button("Комнаты");
                    if set_focus {
                        trigger.request_focus();
                    }
                    button(&trigger, egui::Popup::menu(&trigger), |menu| {
                        if menu.button("Создать").clicked() {
                            count += 1;
                            menu.close();
                        }
                    });
                },
            );
            output.textures_delta.clear();
            count
        };
        let enter = || press(egui::Key::Enter, egui::Modifiers::NONE);
        draw(vec![], true);
        assert_eq!(draw(enter(), false), 0);
        assert_eq!(draw(vec![], false), 0);
        assert_eq!(draw(enter(), false), 1);
    }

    #[test]
    fn message_menu_preserves_child_clicks_and_opens_over_the_same_button() {
        let context = egui::Context::default();
        crate::ui::theme::apply_theme(&context);
        let mut button = egui::Rect::NOTHING;
        let mut clicked = false;
        let mut menu_open = false;
        let mut draw = |events| {
            clicked = false;
            menu_open = false;
            let mut output = context.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |interface| {
                    let row =
                        egui::Frame::new().show(interface, |interface| interface.button("🔥 1"));
                    button = row.inner.rect;
                    clicked = row.inner.clicked();
                    over_children(
                        interface,
                        &row.response,
                        egui::Id::new("message"),
                        "Действия",
                        None,
                        |interface| {
                            menu_open = true;
                            interface.label("Добавить реакцию");
                        },
                    );
                },
            );
            output.textures_delta.clear();
            (button, clicked, menu_open)
        };
        let (rect, _, _) = draw(vec![]);
        let position = rect.center();
        let pointer = |button, pressed| {
            vec![
                egui::Event::PointerMoved(position),
                egui::Event::PointerButton {
                    pos: position,
                    button,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ]
        };
        draw(pointer(egui::PointerButton::Primary, true));
        let (_, clicked, open) = draw(pointer(egui::PointerButton::Primary, false));
        assert!(
            clicked && !open,
            "The row must not intercept its reaction button"
        );
        draw(pointer(egui::PointerButton::Secondary, true));
        let (_, _, open) = draw(pointer(egui::PointerButton::Secondary, false));
        assert!(
            open,
            "Right-click must still open the message menu over a child widget"
        );
    }
}
