use super::{Controller, DesktopRoomWorkspace, Intent};
use crate::{
    media::device_catalog::{DesktopDeviceCatalog, DeviceScan},
    profile_settings::{Settings, persist_preferences},
};
use campfire_application::{
    capture_catalog::CaptureJob,
    devices::{AudioDevices, DeviceCatalog},
    room::RoomEvent,
    session::QueueUnavailable,
    voice::settings::{
        CaptureEffects, InputProcessing, Preferences, SaveError, ScanError, Workspace,
    },
};
use std::sync::mpsc::{self, Receiver, TryRecvError};

#[derive(Default)]
pub(super) struct Requests {
    scanning: Option<DeviceScan<AudioDevices>>,
    saving: Option<Receiver<Result<(), SaveError>>>,
}

impl Workspace for DesktopRoomWorkspace {
    fn refresh_devices(&mut self) -> Result<(), ScanError> {
        if self.voice_preferences.scanning.is_none() {
            let scan = DesktopDeviceCatalog.scan_audio().map_err(|error| {
                eprintln!("audio devices: {error:#}");
                ScanError
            })?;
            self.voice_preferences.scanning = Some(scan);
        }
        Ok(())
    }

    fn poll_devices(&mut self) -> Option<Result<AudioDevices, ScanError>> {
        let result = match self.voice_preferences.scanning.as_ref()?.poll() {
            Ok(Some(devices)) => Ok(devices),
            Ok(None) => return None,
            Err(error) => {
                eprintln!("audio devices: {error:#}");
                Err(ScanError)
            }
        };
        self.voice_preferences.scanning = None;
        Some(result)
    }

    fn save_voice_preferences(&mut self, preferences: Preferences) -> Result<(), QueueUnavailable> {
        if self.voice_preferences.saving.is_some() {
            return Err(QueueUnavailable::Full);
        }
        let (complete, result) = mpsc::sync_channel(1);
        self.queue(Intent::SaveVoicePreferences {
            preferences,
            complete,
        })?;
        self.voice_preferences.saving = Some(result);
        Ok(())
    }

    fn poll_voice_preferences_save(&mut self) -> Option<Result<(), SaveError>> {
        let result = match self.voice_preferences.saving.as_ref()?.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => Err(SaveError::WorkspaceClosed),
        };
        self.voice_preferences.saving = None;
        Some(result)
    }
}

pub(crate) fn read(settings: &Settings) -> Preferences {
    Preferences {
        input_device: settings.input_device.clone(),
        output_device: settings.output_device.clone(),
        processing: InputProcessing {
            gain_percent: settings.microphone_gain_percent,
            echo_cancellation: settings.echo_cancellation,
            effects: CaptureEffects {
                noise_suppression: settings.noise_suppression,
                automatic_gain: settings.automatic_gain,
            },
            activation: settings.voice_activation,
        },
        push_to_talk: settings.push_to_talk,
    }
}

fn write(settings: &mut Settings, preferences: &Preferences) {
    settings.input_device.clone_from(&preferences.input_device);
    settings
        .output_device
        .clone_from(&preferences.output_device);
    settings.microphone_gain_percent = preferences.processing.gain_percent;
    settings.echo_cancellation = preferences.processing.echo_cancellation;
    settings.noise_suppression = preferences.processing.effects.noise_suppression;
    settings.automatic_gain = preferences.processing.effects.automatic_gain;
    settings.voice_activation = preferences.processing.activation;
    settings.push_to_talk = preferences.push_to_talk;
}

impl Controller {
    pub(super) fn save_voice_preferences(
        &mut self,
        mut preferences: Preferences,
    ) -> Result<(), SaveError> {
        preferences.normalize();
        let previous = read(&self.settings);
        if previous == preferences {
            return Ok(());
        }
        if let Some(session) = &mut self.room {
            let state = session.voice.state();
            let changed =
                session
                    .voice
                    .change_devices(&session.connection, &previous, &preferences);
            if session.voice.state() != state {
                self.output
                    .send(RoomEvent::VoiceChanged(session.voice.state()));
            }
            changed?;
        }

        write(&mut self.settings, &preferences);
        match persist_preferences(&self.paths.settings, &self.settings) {
            Ok(()) => Ok(()),
            Err(error) => {
                eprintln!("voice settings: {error:#}");
                write(&mut self.settings, &previous);
                if let Some(session) = &mut self.room
                    && session
                        .voice
                        .change_devices(&session.connection, &preferences, &previous)
                        .is_err()
                {
                    session.voice.stop(&session.connection);
                    self.output
                        .send(RoomEvent::VoiceChanged(session.voice.state()));
                }
                Err(SaveError::Persist)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use campfire_application::voice::settings::NoiseSuppression;
    use serde_json::json;

    #[test]
    fn applying_voice_preferences_preserves_the_portable_profile_format() {
        let mut settings: Settings = serde_json::from_value(json!({
            "name": "Test profile",
            "input_device": "saved input",
            "output_device": "saved output",
            "microphone_gain_percent": 185,
            "noise_suppression": "moderate",
            "push_to_talk": true,
        }))
        .unwrap();
        let mut preferences = read(&settings);
        assert_eq!(preferences.input_device, "saved input");
        assert_eq!(preferences.processing.gain_percent, 185);
        assert_eq!(
            preferences.processing.effects.noise_suppression,
            NoiseSuppression::Moderate
        );
        assert!(preferences.push_to_talk);

        preferences.input_device.clear();
        preferences.processing.gain_percent = u16::MAX;
        preferences.processing.activation.threshold_decibels = 0;
        preferences.processing.activation.release_milliseconds = u16::MAX;
        preferences.push_to_talk = false;
        preferences.normalize();
        write(&mut settings, &preferences);

        let saved = serde_json::to_value(&settings).unwrap();
        assert_eq!(saved["name"], "Test profile");
        assert_eq!(saved["input_device"], "");
        assert_eq!(saved["output_device"], "saved output");
        assert_eq!(saved["microphone_gain_percent"], 1000);
        assert_eq!(saved["voice_activation"]["threshold_decibels"], -10);
        assert_eq!(saved["voice_activation"]["release_milliseconds"], 1000);
        assert_eq!(saved["push_to_talk"], false);
        assert_eq!(read(&settings), preferences);
    }
}
