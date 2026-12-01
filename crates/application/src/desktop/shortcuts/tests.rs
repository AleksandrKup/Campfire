use super::*;

#[test]
fn existing_four_shortcuts_load_unchanged_and_the_overlay_is_an_independent_optional_binding() {
    let mut original = Preferences::default();
    original.entries[0].enabled = true;
    let mut legacy = serde_json::to_value(&original).unwrap();
    legacy.as_object_mut().unwrap().remove("overlay");
    assert_eq!(legacy["entries"].as_array().unwrap().len(), 4);
    let mut restored: Preferences = serde_json::from_value(legacy).unwrap();
    assert_eq!(restored.entries, original.entries);
    assert!(!restored.overlay.enabled);
    restored.overlay = restored.entries[0];
    let (active, errors) = validated(&restored, None);
    assert!(active[0].is_none() && active[4].is_none());
    assert_eq!(errors.len(), 2);
    restored.overlay.binding.virtual_key = 0x75;
    assert!(validated(&restored, None).0[4].is_some());
}

#[test]
fn defaults_do_not_register_and_duplicate_bindings_disable_both_actions() {
    let mut preferences: Preferences = serde_json::from_str("{}").unwrap();
    assert_eq!(preferences, Preferences::default());
    assert_eq!(validated(&preferences, None).0, [None; ACTION_COUNT]);
    preferences.entries[0].enabled = true;
    preferences.entries[1] = preferences.entries[0];
    let (active, errors) = validated(&preferences, None);
    assert_eq!(active, [None; ACTION_COUNT]);
    assert_eq!(errors.len(), 2);
    let restored: Preferences =
        serde_json::from_slice(&serde_json::to_vec(&preferences).unwrap()).unwrap();
    assert_eq!(restored, preferences);
}

#[test]
fn talk_modifiers_reserve_overlapping_chords_and_invalid_keys_never_register() {
    let mut preferences = Preferences::default();
    preferences.entries[0].enabled = true;
    let binding = &mut preferences.entries[0].binding;
    binding.control = true;
    binding.shift = true;
    let talk = TalkShortcut {
        virtual_key: binding.virtual_key,
        ..Default::default()
    };
    assert!(validated(&preferences, Some(talk)).0[0].is_none());
    let right_control = TalkShortcut {
        virtual_key: 0xa3,
        ..Default::default()
    };
    assert!(validated(&preferences, Some(right_control)).0[0].is_none());
    assert!(validated(&preferences, Some(TalkShortcut::default())).0[0].is_some());
    for virtual_key in [0, 0x7b, 0xffff, 0x41] {
        preferences.entries[0].binding = Binding {
            virtual_key,
            ..Default::default()
        };
        assert!(validated(&preferences, None).0[0].is_none());
    }
}

#[test]
fn all_five_actions_keep_their_persisted_slots_and_talk_priority() {
    let mut preferences = Preferences::default();
    let expected = [0x78, 0x79, 0x7a, 0x76, 0x75];
    for (action, key) in Action::ALL.into_iter().zip(expected) {
        let mut entry = preferences.entry(action);
        assert_eq!(entry.binding.virtual_key, key);
        entry.enabled = true;
        preferences.set_entry(action, entry);
    }

    let serialized = serde_json::to_value(&preferences).unwrap();
    assert_eq!(serialized["entries"].as_array().unwrap().len(), 4);
    assert_eq!(serialized["overlay"]["binding"]["virtual_key"], expected[4]);
    assert_eq!(
        serde_json::from_value::<Preferences>(serialized).unwrap(),
        preferences
    );
    for (index, key) in expected.into_iter().enumerate() {
        let (active, errors) = validated(
            &preferences,
            Some(TalkShortcut {
                virtual_key: key,
                ..TalkShortcut::default()
            }),
        );
        assert!(active[index].is_none());
        assert_eq!(active.into_iter().flatten().count(), 4);
        assert_eq!(errors.len(), 1);
    }
}
