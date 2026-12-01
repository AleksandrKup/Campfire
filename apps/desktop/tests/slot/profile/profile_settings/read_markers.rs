use campfire_domain::chat::read_markers::ReadMarkers;
use campfire_networking::chat::ChatMessage;
fn message(author: &str, id: &str, timestamp: u64) -> ChatMessage {
    ChatMessage {
        attachments: Vec::new(),
        image_previews: Default::default(),
        channel: campfire_domain::chat::channels::TextChannel::General,
        revision: None,
        id: id.into(),
        author: author.into(),
        name: author.into(),
        text: id.into(),
        timestamp,
        attachment: None,
        media: None,
        reply_to: None,
    }
}

#[test]
fn same_id_from_two_authors_keeps_the_unread_boundary_on_the_correct_message() {
    let first = message("first-author", "same-id", 1);
    let second = message("second-author", "same-id", 2);
    let mut markers = ReadMarkers::default();
    markers.read_all("room", Some(&first));
    markers.receive("room", &second, "self");
    let mut restored: ReadMarkers =
        serde_json::from_slice(&serde_json::to_vec(&markers).unwrap()).unwrap();
    restored.reconcile("room", &[first.clone(), second.clone()], "self");
    assert_eq!(restored.count("room"), 1);
    assert!(restored.first("room").unwrap().matches(&second));
    assert!(!restored.first("room").unwrap().matches(&first));
}

#[test]
fn persisted_cursor_keeps_the_existing_compound_message_key_format() {
    let first = message("first-author", "same-id", 1);
    let second = message("second-author", "same-id", 2);
    let stored = serde_json::json!({
        "rooms": {
            "room": {
                "last_read": {"author": "first-author", "id": "same-id"},
                "first_unread": {"author": "second-author", "id": "same-id"},
                "unread": 1,
                "read_saved_history_on_open": false
            }
        }
    });
    let mut restored: ReadMarkers = serde_json::from_value(stored.clone()).unwrap();
    assert!(!restored.reconcile("room", &[first, second], "self"));
    assert_eq!(serde_json::to_value(restored).unwrap(), stored);
}

#[test]
fn markers_survive_restart_room_switches_and_sender_clock_changes() {
    let old = message("friend", "old", 100);
    let first = message("friend", "first", 9_000_000);
    let own = message("self", "own", 300);
    let second = message("friend", "second", 1);
    let mut markers = ReadMarkers::default();
    markers.reconcile("room-a", std::slice::from_ref(&old), "self");
    assert_eq!(markers.count("room-a"), 0);
    markers.receive("room-a", &first, "self");
    assert!(!markers.receive("room-a", &own, "self"));
    markers.receive("room-a", &second, "self");
    markers.receive("room-b", &message("other", "same-first-id", 0), "self");
    let mut restored: ReadMarkers =
        serde_json::from_slice(&serde_json::to_vec(&markers).unwrap()).unwrap();
    restored.reconcile("room-a", &[old, first.clone(), own, second.clone()], "self");
    assert_eq!(restored.count("room-a"), 2);
    assert!(restored.first("room-a").unwrap().matches(&first));
    assert_eq!(restored.count("room-b"), 1);
    restored.read_all("room-a", Some(&second));
    assert_eq!(restored.count("room-a"), 0);
    assert!(restored.first("room-a").is_none());
    assert_eq!(restored.count("room-b"), 1);
}
#[test]
fn history_written_before_marker_save_is_recovered_as_unread() {
    let old = message("friend", "read", 100);
    let own = message("self", "own", 200);
    let new = message("friend", "new", 1);
    for initially_empty in [false, true] {
        let mut markers = ReadMarkers::default();
        markers.read_all("room", (!initially_empty).then_some(&old));
        let saved = serde_json::to_vec(&markers).unwrap();
        markers.receive("room", &new, "self");
        // History has reached disk, but the debounced settings write has not.
        let mut restored: ReadMarkers = serde_json::from_slice(&saved).unwrap();
        let mut history = Vec::new();
        if !initially_empty {
            history.push(old.clone());
        }
        history.extend([own.clone(), new.clone()]);
        restored.reconcile("room", &history, "self");
        assert_eq!(restored.count("room"), 1);
        assert!(restored.first("room").unwrap().matches(&new));
        assert!(!restored.reconcile("room", &history, "self"));
    }
}

#[test]
fn an_empty_room_needs_a_saved_initial_cursor_before_its_first_delivery() {
    let mut markers = ReadMarkers::default();
    let empty_history: &[ChatMessage] = &[];
    assert!(!markers.contains_room("room"));
    assert!(markers.reconcile("room", empty_history, "self"));
    assert!(markers.contains_room("room"));
    assert!(!markers.reconcile("room", empty_history, "self"));
    let saved_initial_cursor = serde_json::to_vec(&markers).unwrap();
    let mut restored: ReadMarkers = serde_json::from_slice(&saved_initial_cursor).unwrap();
    let first = message("friend", "first", 1);
    restored.reconcile("room", std::slice::from_ref(&first), "self");
    assert_eq!(restored.count("room"), 1);
    assert!(restored.first("room").unwrap().matches(&first));
}

#[test]
fn legacy_import_and_explicit_closed_room_action_read_saved_history_once() {
    let old = message("friend", "old", 100);
    let new = message("friend", "new", 1);
    for explicitly_read in [false, true] {
        let mut markers = ReadMarkers::default();
        if explicitly_read {
            markers.receive("room", &old, "self");
            assert!(markers.read_unloaded("room"));
            assert!(!markers.read_unloaded("room"));
        }
        let mut restored: ReadMarkers =
            serde_json::from_slice(&serde_json::to_vec(&markers).unwrap()).unwrap();
        restored.reconcile("room", std::slice::from_ref(&old), "self");
        assert_eq!(restored.count("room"), 0);
        restored.reconcile("room", &[old.clone(), new.clone()], "self");
        assert_eq!(restored.count("room"), 1);
        assert!(restored.first("room").unwrap().matches(&new));
    }
}

#[test]
fn retained_history_rebases_a_deleted_boundary_without_marking_remaining_messages_read() {
    let old = message("friend", "read", 0);
    let first = message("friend", "unread-1", 1);
    let second = message("friend", "unread-2", 2);
    let mut markers = ReadMarkers::default();
    markers.read_all("room", Some(&old));
    markers.receive("room", &first, "self");
    markers.receive("room", &second, "self");
    markers.reconcile("room", std::slice::from_ref(&second), "self");
    assert_eq!(markers.count("room"), 1);
    assert!(markers.first("room").unwrap().matches(&second));
    markers.reconcile("room", std::iter::empty::<&ChatMessage>(), "self");
    assert_eq!(markers.count("room"), 0);
    assert!(markers.first("room").is_none());
}
