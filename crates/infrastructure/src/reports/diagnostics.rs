use anyhow::{Context, Result};
use campfire_application::diagnostics::Snapshot;
use serde::Serialize;
use std::{
    fs,
    path::{Path, PathBuf},
};

#[derive(Serialize)]
struct ApplicationInfo {
    version: &'static str,
    operating_system: &'static str,
    architecture: &'static str,
    debug_build: bool,
}

#[derive(Serialize)]
struct DiagnosticReport {
    schema_version: u32,
    generated_at_unix_seconds: u64,
    application: ApplicationInfo,
    #[serde(flatten)]
    snapshot: Snapshot,
}

/// Write a new version-1 diagnostics report into the active portable profile.
pub fn save_diagnostics(
    settings_directory: &Path,
    application_version: &'static str,
    snapshot: Snapshot,
) -> Result<PathBuf> {
    let report = DiagnosticReport {
        schema_version: 1,
        generated_at_unix_seconds: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs(),
        application: ApplicationInfo {
            version: application_version,
            operating_system: std::env::consts::OS,
            architecture: std::env::consts::ARCH,
            debug_build: cfg!(debug_assertions),
        },
        snapshot,
    };
    let directory = settings_directory.join("Diagnostics");
    fs::create_dir_all(&directory).context("create the diagnostics directory")?;
    let path = directory.join(format!(
        "campfire-diagnostics-{}-{}.json",
        report.generated_at_unix_seconds,
        crate::random_id(),
    ));
    let bytes = serde_json::to_vec_pretty(&report)?;
    crate::storage::write_atomically(&path, &bytes).context("write the diagnostics report")?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use campfire_application::diagnostics::{EncoderBackend, ScreenSnapshot, SessionSnapshot};

    #[test]
    fn portable_reports_keep_only_known_constant_strings_and_do_not_replace_previous_exports() {
        fn check_strings(value: &serde_json::Value) {
            match value {
                serde_json::Value::String(text) => assert!(
                    [
                        env!("CARGO_PKG_VERSION"),
                        std::env::consts::OS,
                        std::env::consts::ARCH,
                        "hardware",
                        "software",
                        "mediafoundation",
                        "openh264",
                    ]
                    .contains(&text.as_str()),
                    "Unexpected free-form string in diagnostic report"
                ),
                serde_json::Value::Object(fields) => fields.values().for_each(check_strings),
                serde_json::Value::Array(values) => values.iter().for_each(check_strings),
                _ => {}
            }
        }
        let root = crate::storage::test_fixture_root()
            .join(format!("diagnostic-test-{}", crate::random_id()));
        let settings = root.join("DataCampfire/Settings");
        let snapshot = || Snapshot {
            session: SessionSnapshot {
                saved_rooms_count: 3,
                saved_friends_count: 10,
                ..Default::default()
            },
            screen: ScreenSnapshot {
                active_encoder: Some(EncoderBackend::OpenH264),
                sharing: true,
                ..Default::default()
            },
            ..Default::default()
        };
        let first = save_diagnostics(&settings, env!("CARGO_PKG_VERSION"), snapshot()).unwrap();
        let first_bytes = fs::read(&first).unwrap();
        let second = save_diagnostics(&settings, env!("CARGO_PKG_VERSION"), snapshot()).unwrap();
        assert_ne!(first, second);
        assert!(first.starts_with(settings.join("Diagnostics")));
        assert_eq!(fs::read(&first).unwrap(), first_bytes);
        let value: serde_json::Value = serde_json::from_slice(&first_bytes).unwrap();
        check_strings(&value);
        assert_eq!(value["session"]["saved_rooms_count"], 3);
        assert_eq!(value["session"]["saved_friends_count"], 10);
        assert_eq!(value["screen"]["active_encoder"], "openh264");
        assert_eq!(value["schema_version"], 1);
        assert_eq!(fs::read_dir(first.parent().unwrap()).unwrap().count(), 2);
        let blocked = root.join("blocked-settings");
        fs::write(&blocked, b"preserve this file").unwrap();
        assert!(save_diagnostics(&blocked, env!("CARGO_PKG_VERSION"), snapshot()).is_err());
        assert_eq!(fs::read(&blocked).unwrap(), b"preserve this file");
        fs::remove_dir_all(root).unwrap();
    }
}
