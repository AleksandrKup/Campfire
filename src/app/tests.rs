use super::{Settings, load_settings};

#[test]
fn profiles_without_interface_scale_keep_windows_scaling() {
    let settings: Settings = serde_json::from_str(r#"{"schema_version":1}"#).unwrap();
    assert_eq!(
        serde_json::to_value(settings).unwrap()["interface_scale_percent"],
        100
    );
}

#[test]
fn future_profile_with_changed_field_type_is_never_replaced() {
    let directory = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join(format!(
            "future-profile-{}",
            crate::networking::room::random_id()
        ));
    std::fs::create_dir_all(&directory).unwrap();
    let path = directory.join("settings.json");
    let original = br#"{"schema_version":2,"name":{"changed":"type"}}"#;
    std::fs::write(&path, original).unwrap();
    assert!(load_settings(&directory).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), original);
    assert!(!directory.join("Recovery").exists());
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn legacy_profile_keeps_unknown_fields_when_saved() {
    let directory = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join(format!(
            "legacy-profile-{}",
            crate::networking::room::random_id()
        ));
    std::fs::create_dir_all(&directory).unwrap();
    let path = directory.join("settings.json");
    std::fs::write(&path, br#"{"name":"Legacy","extension":{"enabled":true}}"#).unwrap();
    let loaded = load_settings(&directory).unwrap();
    assert_eq!(loaded.value.schema_version, 1);
    assert_eq!(loaded.value.name, "Legacy");
    assert_eq!(loaded.value.microphone_gain_percent, 100);
    crate::storage::save_json(&path, &loaded.value).unwrap();
    let value: serde_json::Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    assert_eq!(value["extension"]["enabled"], true);
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn background_calls_require_an_explicit_profile_setting() {
    let legacy: Settings = serde_json::from_str("{}").unwrap();
    assert!(!legacy.close_to_tray);
    let opted_in: Settings = serde_json::from_str(r#"{"close_to_tray":true}"#).unwrap();
    assert!(opted_in.close_to_tray);
    let restored: Settings =
        serde_json::from_slice(&serde_json::to_vec(&opted_in).unwrap()).unwrap();
    assert!(restored.close_to_tray);
}
#[test]
fn saved_audio_gains_survive_profile_reload_and_rename() {
    let mut settings = Settings::default();
    settings.voice_volumes.insert("alice-key".into(), 200);
    settings.voice_volumes.insert("bob-key".into(), 35);
    settings.microphone_gain_percent = 200;
    settings.name = "Renamed profile".into();
    let restored: Settings =
        serde_json::from_slice(&serde_json::to_vec(&settings).unwrap()).unwrap();
    assert_eq!(restored.voice_volumes["alice-key"], 200);
    assert_eq!(restored.voice_volumes["bob-key"], 35);
    assert_eq!(restored.microphone_gain_percent, 200);
    assert_eq!(restored.voice_volumes.get("new-friend"), None);
}

#[test]
fn readable_setting_names_preserve_existing_profile_keys() {
    let legacy = serde_json::json!({"name": "Test", "screen_fps": 30, "screen_mbps": 25});
    let settings: Settings = serde_json::from_value(legacy).unwrap();
    assert_eq!(settings.screen_frames_per_second, 30);
    assert_eq!(settings.screen_megabits_per_second, 25);
    let serialized = serde_json::to_value(settings).unwrap();
    assert_eq!(serialized["screen_fps"], 30);
    assert_eq!(serialized["screen_mbps"], 25);
    assert!(serialized.get("screen_frames_per_second").is_none());
}
