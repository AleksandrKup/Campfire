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
fn native_chords_use_physical_keys_and_only_consume_the_matching_modifiers() {
    let binding = Binding {
        virtual_key: 0x4d,
        control: true,
        shift: true,
        alt: false,
    };
    let mut event = egui::Event::Key {
        key: egui::Key::F,
        physical_key: Some(egui::Key::M),
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::CTRL | egui::Modifiers::SHIFT,
    };
    assert!(matches_event(binding, &event));
    if let egui::Event::Key { modifiers, .. } = &mut event {
        modifiers.alt = true;
    }
    assert!(!matches_event(binding, &event));
    assert_eq!(
        egui_key(Binding {
            virtual_key: 0x30,
            ..Default::default()
        }),
        Some(egui::Key::Num0)
    );
}
