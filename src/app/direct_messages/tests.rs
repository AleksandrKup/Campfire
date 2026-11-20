use super::*;

fn conversation() -> (DirectChat, Settings, EndpointId) {
    let contact = iroh::SecretKey::generate().public();
    let mut settings = Settings::default();
    settings.friends.push(crate::networking::contacts::Friend {
        name: "Synthetic friend".into(),
        address: contact.into(),
        room_peer: iroh::SecretKey::generate().public().to_string(),
        token: "synthetic-token".into(),
    });
    let chat = DirectChat {
        conversation: Some(Conversation {
            contact,
            entries: Vec::new(),
            draft: String::new(),
            sending: None,
            loading: false,
            status: None,
        }),
        ..Default::default()
    };
    (chat, settings, contact)
}

#[test]
fn an_open_but_hidden_direct_conversation_keeps_received_messages_unread() {
    let (mut chat, settings, contact) = conversation();
    let entry = Entry {
        message: Message::new("Arrived while the dialog was hidden").unwrap(),
        delivery: Delivery::Received,
    };
    chat.handle(DirectEvent::Received { contact, entry }, &settings);
    assert_eq!(chat.conversation.as_ref().unwrap().entries.len(), 1);
    assert!(
        chat.has_unread(contact),
        "An existing conversation is not proof that its message was displayed"
    );
}

fn received(chat: &mut DirectChat, settings: &Settings, contact: EndpointId) {
    chat.handle(
        DirectEvent::Received {
            contact,
            entry: Entry {
                message: Message::new("Unread message").unwrap(),
                delivery: Delivery::Received,
            },
        },
        settings,
    );
}
fn foreground_input() -> egui::RawInput {
    let mut input = egui::RawInput {
        focused: true,
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(600.0, 400.0),
        )),
        ..Default::default()
    };
    let viewport = input.viewports.entry(egui::ViewportId::ROOT).or_default();
    viewport.focused = Some(true);
    viewport.minimized = Some(false);
    viewport.occluded = Some(false);
    input
}
#[derive(Clone, Copy)]
struct ReadView {
    name: &'static str,
    focused: bool,
    minimized: bool,
    occluded: bool,
    rendered: bool,
    at_bottom: bool,
    obstructed: bool,
}
impl Default for ReadView {
    fn default() -> Self {
        Self {
            name: "visible",
            focused: true,
            minimized: false,
            occluded: false,
            rendered: true,
            at_bottom: true,
            obstructed: false,
        }
    }
}
#[test]
fn only_a_rendered_foreground_dialog_at_the_end_of_history_clears_the_badge() {
    for (view, expected_unread) in [
        (ReadView::default(), false),
        (
            ReadView {
                name: "background",
                focused: false,
                ..Default::default()
            },
            true,
        ),
        (
            ReadView {
                name: "minimized",
                minimized: true,
                ..Default::default()
            },
            true,
        ),
        (
            ReadView {
                name: "occluded",
                occluded: true,
                ..Default::default()
            },
            true,
        ),
        (
            ReadView {
                name: "not rendered or loading",
                rendered: false,
                ..Default::default()
            },
            true,
        ),
        (
            ReadView {
                name: "older messages",
                at_bottom: false,
                ..Default::default()
            },
            true,
        ),
        (
            ReadView {
                name: "covered by a dialog",
                obstructed: true,
                ..Default::default()
            },
            true,
        ),
    ] {
        let (mut chat, settings, contact) = conversation();
        received(&mut chat, &settings, contact);
        let context = egui::Context::default();
        let mut input = foreground_input();
        input.focused = view.focused;
        let viewport = input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap();
        viewport.focused = Some(view.focused);
        viewport.minimized = Some(view.minimized);
        viewport.occluded = Some(view.occluded);
        let mut output = context.run_ui(input, |interface| {
            interface.label("Direct message");
            chat.acknowledge_visible(
                interface.ctx(),
                contact,
                view.rendered,
                view.at_bottom,
                view.obstructed,
            );
        });
        output.textures_delta.clear();
        assert_eq!(chat.has_unread(contact), expected_unread, "{}", view.name);
        assert_eq!(chat.conversation.as_ref().unwrap().entries.len(), 1);
    }
}
#[test]
fn scrolling_older_direct_messages_does_not_acknowledge_a_new_message_below_the_viewport() {
    let (mut chat, settings, contact) = conversation();
    received(&mut chat, &settings, contact);
    let context = egui::Context::default();
    for (offset, expected_unread) in [(0.0, true), (1_000_000.0, false)] {
        let mut output = context.run_ui(foreground_input(), |interface| {
            let history = egui::ScrollArea::vertical()
                .id_salt("direct_history_test")
                .max_height(100.0)
                .auto_shrink([false, false])
                .vertical_scroll_offset(offset)
                .show(interface, |interface| {
                    for index in 0..40 {
                        interface.label(format!("Message {index}"));
                    }
                });
            let at_bottom = history.state.offset.y + history.inner_rect.height()
                >= history.content_size.y - 2.0;
            chat.acknowledge_visible(interface.ctx(), contact, true, at_bottom, false);
        });
        output.textures_delta.clear();
        assert_eq!(chat.has_unread(contact), expected_unread);
    }
}
#[test]
fn a_modal_layer_prevents_read_acknowledgement_even_without_an_application_flag() {
    let (mut chat, settings, contact) = conversation();
    received(&mut chat, &settings, contact);
    let context = egui::Context::default();
    for acknowledge in [false, true] {
        let mut output = context.run_ui(foreground_input(), |interface| {
            egui::Modal::new(egui::Id::new("covering_modal")).show(interface.ctx(), |interface| {
                interface.label("Another dialog");
            });
            if acknowledge {
                chat.acknowledge_visible(interface.ctx(), contact, true, true, false);
            }
        });
        output.textures_delta.clear();
    }
    assert!(chat.has_unread(contact));
}
