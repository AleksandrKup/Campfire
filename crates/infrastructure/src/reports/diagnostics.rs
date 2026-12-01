use anyhow::{Context, Result};
use serde::Serialize;
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

#[derive(Default, Serialize)]
pub struct SessionSnapshot {
    pub room_connected: bool,
    pub saved_rooms_count: usize,
    pub saved_friends_count: usize,
    pub online_friends_count: usize,
    pub room_members_count: usize,
    pub voice_members_count: usize,
    pub loaded_messages_count: usize,
    pub active_downloads_count: usize,
    pub video_players_count: usize,
}

#[derive(Default, Serialize)]
pub struct AudioSnapshot {
    pub voice_connected: bool,
    pub microphone_muted: bool,
    pub output_muted: bool,
    pub input_gain_percent: u16,
    pub custom_input_device: bool,
    pub custom_output_device: bool,
    pub push_to_talk: bool,
    pub voice_activation_effective: bool,
    pub activation_threshold_decibels: i16,
    pub activation_release_milliseconds: u16,
    pub local_microphone_check_active: bool,
}

#[derive(Default, Serialize)]
pub struct ScreenSnapshot {
    pub configured_encoder: campfire_application::screen_share::EncoderMode,
    pub active_encoder: Option<String>,
    pub sharing: bool,
    pub system_audio_active: bool,
    pub configured_frames_per_second: u32,
    pub configured_megabits_per_second: Option<u32>,
    pub configured_minimum_mbps: u32,
}

#[derive(Serialize)]
struct ApplicationInfo {
    version: &'static str,
    operating_system: &'static str,
    architecture: &'static str,
    debug_build: bool,
}

#[derive(Serialize)]
pub struct DiagnosticReport {
    schema_version: u32,
    generated_at_unix_seconds: u64,
    application: ApplicationInfo,
    session: SessionSnapshot,
    audio: AudioSnapshot,
    screen: ScreenSnapshot,
}

impl DiagnosticReport {
    pub fn new(
        version: &'static str,
        session: SessionSnapshot,
        audio: AudioSnapshot,
        screen: ScreenSnapshot,
    ) -> Self {
        Self {
            schema_version: 1,
            generated_at_unix_seconds: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs(),
            application: ApplicationInfo {
                version,
                operating_system: std::env::consts::OS,
                architecture: std::env::consts::ARCH,
                debug_build: cfg!(debug_assertions),
            },
            session,
            audio,
            screen,
        }
    }

    pub fn save(&self, settings_directory: &Path) -> Result<PathBuf> {
        let directory = settings_directory.join("Diagnostics");
        fs::create_dir_all(&directory).context("Не удалось создать папку диагностики")?;
        let path = directory.join(format!(
            "campfire-diagnostics-{}-{}.json",
            self.generated_at_unix_seconds,
            crate::random_id(),
        ));
        let temporary = path.with_extension("tmp");
        let bytes = serde_json::to_vec_pretty(self)?;
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)
            .context("Не удалось создать отчёт диагностики")?;
        let result = (|| -> Result<()> {
            file.write_all(&bytes)?;
            file.flush()?;
            file.sync_all()?;
            Ok(())
        })();
        drop(file);
        let result = result.and_then(|()| fs::rename(&temporary, &path).map_err(Into::into));
        if let Err(error) = result {
            if let Err(cleanup) = fs::remove_file(&temporary)
                && cleanup.kind() != std::io::ErrorKind::NotFound
            {
                return Err(
                    anyhow::Error::new(cleanup).context("Не удалось убрать незавершённый отчёт")
                );
            }
            return Err(error.context("Не удалось сохранить диагностику"));
        }
        Ok(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let report = DiagnosticReport::new(
            env!("CARGO_PKG_VERSION"),
            SessionSnapshot {
                saved_rooms_count: 3,
                saved_friends_count: 10,
                ..Default::default()
            },
            AudioSnapshot::default(),
            ScreenSnapshot::default(),
        );
        let first = report.save(&settings).unwrap();
        let first_bytes = fs::read(&first).unwrap();
        let second = report.save(&settings).unwrap();
        assert_ne!(first, second);
        assert!(first.starts_with(settings.join("Diagnostics")));
        assert_eq!(fs::read(&first).unwrap(), first_bytes);
        let value: serde_json::Value = serde_json::from_slice(&first_bytes).unwrap();
        check_strings(&value);
        assert_eq!(value["session"]["saved_rooms_count"], 3);
        assert_eq!(value["session"]["saved_friends_count"], 10);
        assert_eq!(fs::read_dir(first.parent().unwrap()).unwrap().count(), 2);
        let blocked = root.join("blocked-settings");
        fs::write(&blocked, b"preserve this file").unwrap();
        assert!(report.save(&blocked).is_err());
        assert_eq!(fs::read(&blocked).unwrap(), b"preserve this file");
        fs::remove_dir_all(root).unwrap();
    }
}
