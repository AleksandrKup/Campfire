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
