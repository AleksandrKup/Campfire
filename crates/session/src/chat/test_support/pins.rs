use crate::chat::MessageKey;
use crate::profile_settings::PinnedMessages;

fn key(author: &str) -> MessageKey {
    serde_json::from_value(serde_json::json!({"author": author, "id": "same-id"})).unwrap()
}

pub fn pins_are_idempotent_and_scoped_to_room_and_author() {
    let mut pins = PinnedMessages::default();
    for _ in 0..2 {
        pins.set("room-a", key("one"), true).unwrap();
    }
    pins.set("room-b", key("one"), true).unwrap();
    pins.set("room-a", key("two"), true).unwrap();
    assert_eq!(pins.in_room("room-a").count(), 2);
    let json = serde_json::to_value(&pins).unwrap();
    assert_eq!(
        json,
        serde_json::json!([
            {"room_id": "room-a", "key": {"author": "one", "id": "same-id"}},
            {"room_id": "room-b", "key": {"author": "one", "id": "same-id"}},
            {"room_id": "room-a", "key": {"author": "two", "id": "same-id"}}
        ])
    );
    let mut restored: PinnedMessages = serde_json::from_value(json).unwrap();
    assert!(restored.contains("room-a", &key("one")));
    restored.set("room-a", key("one"), false).unwrap();
    assert!(!restored.contains("room-a", &key("one")));
    assert!(restored.contains("room-a", &key("two")));
    assert!(restored.contains("room-b", &key("one")));
}

pub fn reaching_the_limit_does_not_discard_existing_pins_or_prevent_removal() {
    let mut pins = PinnedMessages::default();
    for index in 0..1_000 {
        pins.set(&format!("room-{index}"), key("one"), true)
            .unwrap();
    }
    assert!(pins.set("extra-room", key("one"), true).is_err());
    pins.set("room-0", key("one"), true).unwrap();
    assert!(pins.contains("room-0", &key("one")));
    pins.set("room-0", key("one"), false).unwrap();
    pins.set("extra-room", key("one"), true).unwrap();
}
