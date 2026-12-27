#[cfg(test)]
#[path = "profile_settings/call_layout.rs"]
mod call_layout;
#[cfg(test)]
#[path = "profile_settings/missed_calls.rs"]
mod missed_calls;
#[cfg(test)]
#[path = "profile_settings/read_markers.rs"]
mod read_markers;

#[cfg(test)]
mod tests {
    use crate::profile_settings::*;
    use crate::storage;
    use campfire_application::profile::{Language, Preferences, Store};

    #[test]
    fn new_year_theme_round_trips_without_changing_the_accent() -> anyhow::Result<()> {
        use campfire_application::profile::preferences::{AccentChoice, Appearance, ThemeChoice};
        let directory = storage::test_fixture_root().join(campfire_infrastructure::random_id());
        std::fs::create_dir_all(&directory)?;
        let path = directory.join("settings.json");
        std::fs::write(&path, br#"{"name":"Guest","appearance":{"accent":"blue"}}"#)?;
        let mut settings = load(&directory)?.value;
        assert_eq!(settings.appearance.theme, ThemeChoice::Classic);
        settings.appearance.theme = ThemeChoice::NewYear;
        save(&directory, &settings)?;
        let encoded: serde_json::Value = serde_json::from_slice(&std::fs::read(&path)?)?;
        assert_eq!(encoded["appearance"]["theme"], "new_year");
        assert_eq!(
            load(&directory)?.value.appearance,
            Appearance {
                theme: ThemeChoice::NewYear,
                accent: AccentChoice::Blue
            }
        );
        std::fs::remove_dir_all(directory)?;
        Ok(())
    }

    #[test]
    fn noise_choices_survive_profile_reload_and_protect_against_legacy_overwrite()
    -> anyhow::Result<()> {
        use campfire_application::voice::settings::{NoiseSuppression, NoiseSuppressionAlgorithm};
        let directory = storage::test_fixture_root().join(campfire_infrastructure::random_id());
        std::fs::create_dir_all(&directory)?;
        std::fs::write(directory.join("settings.json"), br#"{"schema_version":7,"name":"Saved name","noise_suppression":"moderate","unrelated_future_option":42}"#)?;
        let mut settings = load(&directory)?.value;
        assert_eq!(settings.noise_suppression.strength_percent, 67);
        assert!(settings.noise_suppression.enabled);
        let desired = NoiseSuppression {
            enabled: false,
            algorithm: NoiseSuppressionAlgorithm::DeepFilterNet,
            strength_percent: 74,
        };
        settings.noise_suppression = desired;
        save(&directory, &settings)?;
        let restored = load(&directory)?.value;
        assert_eq!(restored.noise_suppression, desired);
        assert_eq!(restored.name, "Saved name");
        assert_eq!(restored.extra["unrelated_future_option"], 42);
        let published: serde_json::Value =
            serde_json::from_slice(&std::fs::read(directory.join("settings.json"))?)?;
        assert!(published["schema_version"].as_u64().unwrap() > 7);
        assert_eq!(published["noise_suppression"]["enabled"], false);
        std::fs::remove_dir_all(directory)?;
        Ok(())
    }

    #[test]
    fn screen_bitrate_floor_preserves_legacy_manual_caps() -> anyhow::Result<()> {
        let directory = storage::test_fixture_root().join(campfire_infrastructure::random_id());
        std::fs::create_dir_all(&directory)?;
        let fresh = load(&directory)?.value;
        assert_eq!(fresh.screen_minimum_mbps, 0);
        assert_eq!(fresh.screen_bitrate_limit(), None);
        let reopened: Settings = serde_json::from_value(serde_json::to_value(fresh)?)?;
        assert_eq!(reopened.screen_minimum_mbps, 0);
        for (profile, floor, ceiling) in [
            (serde_json::json!({}), 40, None),
            (serde_json::json!({"screen_minimum_mbps": 40}), 40, None),
            (serde_json::json!({"screen_minimum_mbps": 13}), 13, None),
            (serde_json::json!({"screen_mbps": 12}), 40, None),
            (
                serde_json::json!({"screen_automatic_bitrate": false, "screen_mbps": 12}),
                12,
                Some(12),
            ),
            (serde_json::json!({"screen_minimum_mbps": 0}), 0, None),
            (serde_json::json!({"screen_minimum_mbps": 300}), 100, None),
        ] {
            std::fs::write(
                directory.join("settings.json"),
                serde_json::to_vec(&profile)?,
            )?;
            let settings = load(&directory)?.value;
            let restored: Settings = serde_json::from_value(serde_json::to_value(settings)?)?;
            assert_eq!(restored.screen_minimum_mbps, floor);
            assert_eq!(restored.screen_bitrate_limit(), ceiling);
        }
        std::fs::remove_dir_all(directory)?;
        Ok(())
    }

    #[test]
    fn iced_profile_save_preserves_other_preferences() -> anyhow::Result<()> {
        let directory = storage::initialize()?
            .settings
            .join("Diagnostics")
            .join(campfire_infrastructure::random_id());
        std::fs::create_dir_all(&directory)?;
        let mut settings = Settings {
            name: "Старое имя".into(),
            show_call_chat: false,
            ..Default::default()
        };
        save(&directory, &settings)?;
        JsonProfileStore(directory.clone())
            .save(Preferences {
                name: "Новое имя".into(),
                language: Language::English,
            })
            .map_err(anyhow::Error::from_boxed)?;
        settings.name = "Новое имя".into();
        settings.interface_language = "en".into();
        let saved = load(&directory)?;
        assert_eq!(
            serde_json::to_value(saved.value)?,
            serde_json::to_value(settings)?
        );
        Ok(())
    }

    #[test]
    fn profile_preferences_track_the_committed_primary_after_write_errors() -> anyhow::Result<()> {
        let directory = storage::initialize()?
            .settings
            .join("Diagnostics")
            .join(campfire_infrastructure::random_id());
        let primary_unavailable = directory.join("primary-unavailable");
        let backup_unavailable = directory.join("backup-unavailable");
        std::fs::create_dir_all(primary_unavailable.join("settings.json"))?;
        std::fs::create_dir_all(backup_unavailable.join("settings.backup.json"))?;

        let mut settings = Settings {
            name: "Old name".into(),
            interface_language: "ru".into(),
            ..Default::default()
        };
        let preferences = Preferences {
            name: "New name".into(),
            language: Language::English,
        };
        assert!(
            save_preferences(&primary_unavailable, &mut settings, preferences.clone()).is_err()
        );
        assert_eq!(settings.name, "Old name");
        assert_eq!(settings.interface_language, "ru");

        assert!(save_preferences(
            &backup_unavailable,
            &mut settings,
            preferences
        )?);
        let saved = load(&backup_unavailable)?.value;
        assert_eq!(saved.name, settings.name);
        assert_eq!(saved.interface_language, settings.interface_language);
        assert_eq!(settings.name, "New name");
        assert_eq!(settings.interface_language, "en");

        std::fs::remove_dir_all(directory)?;
        Ok(())
    }
}
