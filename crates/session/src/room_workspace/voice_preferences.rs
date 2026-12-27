use super::{Controller, DesktopRoomWorkspace, Intent};
use crate::profile_settings::{Settings, persist_preferences};
use campfire_application::{
    devices::AudioDevices,
    session::QueueUnavailable,
    voice::settings::{
        CaptureEffects, InputProcessing, MicrophoneLevel, MicrophoneMonitor, MonitorState,
        Preferences, SaveError, ScanError, Workspace,
    },
};
use std::sync::mpsc::{self, Receiver, TryRecvError};

#[derive(Default)]
pub(super) struct Requests {
    scanning: Option<crate::platform::AudioScan>,
    saving: Option<Receiver<Result<(), SaveError>>>,
}

struct MonitorHandle {
    state: tokio::sync::watch::Receiver<MonitorState>,
    processing: tokio::sync::watch::Sender<InputProcessing>,
}

impl MicrophoneMonitor for MonitorHandle {
    fn set_processing(&self, processing: InputProcessing) {
        self.processing.send_replace(processing);
    }

    fn state(&self) -> MonitorState {
        let state = *self.state.borrow();
        if self.state.has_changed().is_err()
            && matches!(state, MonitorState::Starting | MonitorState::Listening(_))
        {
            MonitorState::DeviceFailed
        } else {
            state
        }
    }
}

#[derive(Default)]
pub(super) struct PeakMeter(Option<std::time::Instant>);

impl PeakMeter {
    pub(super) fn sample(&mut self, level: f32, clipped: bool) -> MicrophoneLevel {
        if clipped {
            self.0 = Some(std::time::Instant::now());
        }
        MicrophoneLevel {
            percent: (level.clamp(0.0, 1.0) * 100.0).round() as u8,
            limiting: self
                .0
                .is_some_and(|instant| instant.elapsed() < std::time::Duration::from_millis(700)),
        }
    }
}

pub(super) struct LocalMonitor {
    meter: PeakMeter,
    processing: tokio::sync::watch::Receiver<InputProcessing>,
    check: campfire_audio::microphone_check::MicrophoneCheck,
    status: tokio::sync::watch::Sender<MonitorState>,
}

impl LocalMonitor {
    pub(super) fn start(
        preferences: Preferences,
        processing: tokio::sync::watch::Receiver<InputProcessing>,
        status: tokio::sync::watch::Sender<MonitorState>,
    ) -> Option<Self> {
        if status.is_closed() {
            return None;
        }
        let check =
            campfire_audio::microphone_check::MicrophoneCheck::from_preferences(&preferences);
        Some(Self {
            meter: PeakMeter::default(),
            check,
            processing,
            status,
        })
    }

    pub(super) fn poll(&mut self, in_voice: bool) -> bool {
        if self.status.is_closed() {
            return false;
        }
        if self.processing.has_changed().unwrap_or(false) {
            self.check
                .set_processing(*self.processing.borrow_and_update());
        }
        let state = if in_voice {
            MonitorState::MicrophoneInCall
        } else {
            match self.check.poll() {
                Ok(true) if self.check.ready() => MonitorState::Listening(
                    self.meter
                        .sample(self.check.level(), self.check.take_clipped()),
                ),
                Ok(true) => MonitorState::Starting,
                Ok(false) => MonitorState::Finished,
                Err(error) => {
                    eprintln!("microphone test: {error:#}");
                    MonitorState::DeviceFailed
                }
            }
        };
        self.status.send_if_modified(|last| {
            let changed = *last != state;
            *last = state;
            changed
        });
        matches!(state, MonitorState::Starting | MonitorState::Listening(_))
    }
}

impl Workspace for DesktopRoomWorkspace {
    fn input_level(&self) -> MicrophoneLevel {
        *self.input_level.borrow()
    }
    fn check_microphone(
        &self,
        draft: &Preferences,
    ) -> Result<Box<dyn MicrophoneMonitor>, QueueUnavailable> {
        let (status, receiver) = tokio::sync::watch::channel(MonitorState::Starting);
        let (processing, changes) = tokio::sync::watch::channel(draft.effective_processing());
        self.queue(Intent::CheckMicrophone {
            processing: changes,
            preferences: draft.clone(),
            status,
        })?;
        Ok(Box::new(MonitorHandle {
            state: receiver,
            processing,
        }))
    }

    fn refresh_devices(&mut self) -> Result<(), ScanError> {
        if self.voice_preferences.scanning.is_none() {
            let scan = self.media.scan_audio().map_err(|error| {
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

pub fn read(settings: &Settings) -> Preferences {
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
        shortcut: settings.talk_shortcut,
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
    settings.talk_shortcut = preferences.shortcut;
}

impl Controller {
    pub(super) fn save_voice_preferences(
        &mut self,
        preferences: Preferences,
    ) -> Result<(), SaveError> {
        let room = self.room.as_mut();
        let path = &self.paths.settings;
        save_selection(
            &mut self.settings,
            preferences,
            move |previous, next| {
                let change = match room {
                    Some(session) => {
                        session
                            .voice
                            .prepare_devices(&session.connection, previous, next)?
                    }
                    None => None,
                };
                Ok(move || {
                    if let Some(change) = change {
                        change.commit();
                    }
                })
            },
            |settings| {
                persist_preferences(path, settings).map_err(|error| {
                    eprintln!("voice settings: {error:#}");
                    SaveError::Persist
                })
            },
        )
    }
}

fn save_selection<Activate: FnOnce()>(
    settings: &mut Settings,
    mut next: Preferences,
    prepare: impl FnOnce(&Preferences, &Preferences) -> Result<Activate, SaveError>,
    persist: impl FnOnce(&Settings) -> Result<(), SaveError>,
) -> Result<(), SaveError> {
    next.normalize();
    let previous = read(settings);
    if previous == next {
        return Ok(());
    }
    let activate = prepare(&previous, &next)?;
    write(settings, &next);
    if let Err(error) = persist(settings) {
        write(settings, &previous);
        return Err(error);
    }
    activate();
    Ok(())
}

#[cfg(test)]
#[test]
fn rejected_device_selection_keeps_the_saved_headset_and_never_activates_speakers() {
    use std::cell::Cell;
    for failure in [Some(SaveError::InputDevice), Some(SaveError::Persist), None] {
        let mut settings: Settings = serde_json::from_value(serde_json::json!({
            "name": "Test",
            "input_device": "headset mic",
            "output_device": "headset",
        }))
        .unwrap();
        let original = read(&settings);
        let mut next = original.clone();
        next.input_device = "usb mic".into();
        next.output_device = "speakers".into();
        let active = Cell::new("headset");
        let saved = Cell::new(false);
        let result = save_selection(
            &mut settings,
            next.clone(),
            |_, requested| {
                assert_eq!(requested.output_device, "speakers");
                if failure == Some(SaveError::InputDevice) {
                    return Err(SaveError::InputDevice);
                }
                Ok(|| {
                    assert!(saved.get());
                    active.set("speakers");
                })
            },
            |pending| {
                assert_ne!(failure, Some(SaveError::InputDevice));
                assert_eq!(pending.output_device, "speakers");
                assert_eq!(active.get(), "headset");
                if failure == Some(SaveError::Persist) {
                    return Err(SaveError::Persist);
                }
                saved.set(true);
                Ok(())
            },
        );
        assert_eq!(result.err(), failure);
        let expected = if failure.is_some() { original } else { next };
        assert_eq!(read(&settings), expected);
        assert_eq!(active.get(), expected.output_device);
    }
}

#[cfg(feature = "test-support")]
pub(in crate::room_workspace) mod tests {
    use super::*;
    use campfire_application::voice::settings::{NoiseSuppression, NoiseSuppressionAlgorithm};
    use serde_json::json;

    pub fn closing_a_queued_monitor_cancels_it_before_devices_open() {
        let (status, receiver) = tokio::sync::watch::channel(MonitorState::Starting);
        let settings: Settings = serde_json::from_value(json!({"name": "Test"})).unwrap();
        let (processing, changes) = tokio::sync::watch::channel(read(&settings).processing);
        let handle = MonitorHandle {
            state: receiver,
            processing,
        };
        assert_eq!(handle.state(), MonitorState::Starting);
        drop(handle);
        assert!(LocalMonitor::start(read(&settings), changes, status).is_none());
    }

    pub fn closed_monitor_preserves_its_terminal_status() {
        for expected in [
            MonitorState::Finished,
            MonitorState::MicrophoneInCall,
            MonitorState::DeviceFailed,
        ] {
            let (status, receiver) = tokio::sync::watch::channel(MonitorState::Starting);
            let settings: Settings = serde_json::from_value(json!({"name": "Test"})).unwrap();
            let (processing, _) = tokio::sync::watch::channel(read(&settings).processing);
            let handle = MonitorHandle {
                state: receiver,
                processing,
            };
            status.send_replace(expected);
            drop(status);
            assert_eq!(handle.state(), expected);
        }
    }

    pub fn applying_voice_preferences_preserves_the_portable_profile_format() {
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
            NoiseSuppression {
                enabled: true,
                algorithm: NoiseSuppressionAlgorithm::WebRtc,
                strength_percent: 67,
            }
        );
        assert!(preferences.push_to_talk);

        preferences.input_device.clear();
        preferences.processing.gain_percent = u16::MAX;
        preferences.processing.effects.noise_suppression = NoiseSuppression {
            enabled: false,
            algorithm: NoiseSuppressionAlgorithm::DeepFilterNet,
            strength_percent: 74,
        };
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
        assert_eq!(
            saved["noise_suppression"],
            json!({
                "enabled": false, "algorithm": "deep_filter_net", "strength_percent": 74,
            })
        );
        assert_eq!(saved["voice_activation"]["threshold_decibels"], -10);
        assert_eq!(saved["voice_activation"]["release_milliseconds"], 1000);
        assert_eq!(saved["push_to_talk"], false);
        assert_eq!(read(&settings), preferences);
    }
}
