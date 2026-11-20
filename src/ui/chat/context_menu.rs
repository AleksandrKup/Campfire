use eframe::egui;

/// Open over text or child controls without placing a click widget above them.
pub(crate) fn show(
    interface: &mut egui::Ui,
    response: &egui::Response,
    contents: impl FnOnce(&mut egui::Ui),
) {
    let open = interface.rect_contains_pointer(response.interact_rect)
        && interface.input(|input| input.pointer.secondary_clicked());
    egui::Popup::context_menu(response)
        .open_memory(open.then_some(egui::SetOpenCommand::Bool(true)))
        .show(contents);
}

#[cfg(test)]
mod tests {
    use super::*;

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
                    show(interface, &row.response, |interface| {
                        menu_open = true;
                        interface.label("Добавить реакцию");
                    });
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
