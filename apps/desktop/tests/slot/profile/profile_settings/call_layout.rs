use campfire_application::room::layout::{CallLayout, TileKey};

fn person(name: &str) -> TileKey {
    TileKey::Person(name.into())
}

#[test]
fn layout_survives_storage_and_reconnection_in_a_different_member_order() {
    let original = vec![
        TileKey::Stream("friend".into()),
        person("friend"),
        person("other"),
    ];
    let mut layout = CallLayout::default();
    layout.toggle_pin(original[1].clone(), &original);
    assert!(layout.move_relative(&original[2], &original[0], &original));
    let persisted = serde_json::json!({
        "order": [{"Person": "other"}, {"Person": "friend"}, {"Stream": "friend"}],
        "pinned": [{"Person": "friend"}]
    });
    assert_eq!(serde_json::to_value(&layout).unwrap(), persisted);
    let restored: CallLayout = serde_json::from_value(persisted).unwrap();
    let mut reconnected = vec![
        person("other"),
        person("friend"),
        TileKey::Stream("friend".into()),
        person("new"),
    ];
    restored.arrange(&mut reconnected, Clone::clone);
    assert_eq!(
        reconnected,
        vec![
            person("friend"),
            person("other"),
            TileKey::Stream("friend".into()),
            person("new")
        ]
    );
}

#[test]
fn hidden_tiles_keep_their_position_and_pin_groups_cannot_be_crossed() {
    let all = vec![person("first"), person("hidden"), person("last")];
    let mut layout = CallLayout::default();
    layout.toggle_pin(all[0].clone(), &all);
    layout.toggle_pin(all[0].clone(), &all);
    assert!(layout.move_relative(&all[2], &all[0], &[all[0].clone(), all[2].clone()]));
    let mut visible_again = all.clone();
    layout.arrange(&mut visible_again, Clone::clone);
    assert_eq!(
        visible_again,
        vec![person("last"), person("hidden"), person("first")]
    );
    layout.toggle_pin(all[2].clone(), &all);
    assert!(!layout.move_relative(&all[0], &all[2], &all));
    assert!(!layout.move_relative(&all[0], &person("absent"), &all));
}
